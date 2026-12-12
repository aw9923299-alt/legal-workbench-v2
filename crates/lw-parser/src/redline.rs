//! Byte-range splicing. Never serialize an untouched XML subtree.
use super::{LegalDocumentAst, MAX_FILE, ParseError::*, Result, parse};
use lw_kernel::{EditKind::*, RedlineEdit as Edit, SkippedEdit};
use roxmltree::{Document, Node};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Cursor, Read, Write},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const T: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const O: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const DOC: &str = "word/document.xml";
const NOTES: &str = "word/comments.xml";
const REL: &str = "word/_rels/document.xml.rels";
const TYPES: &str = "[Content_Types].xml";
type Parts = BTreeMap<String, Vec<u8>>;
type Runs<'a> = BTreeMap<(usize, usize), Vec<(usize, &'a Edit)>>;
pub struct Output {
    pub docx: Vec<u8>,
    pub markdown: String,
    pub skipped_edits: Vec<SkippedEdit>,
}
fn esc(s: &str) -> String {
    quick_xml::escape::escape(s).into_owned()
}
fn md(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('<', "\\<")
        .replace('>', "\\>")
        .replace(['\r', '\n'], "<br>")
}
fn xml(s: &str) -> Result<Document<'_>> {
    Document::parse(s).map_err(|_| Invalid)
}
fn part<'a>(p: &'a Parts, n: &str) -> Result<&'a str> {
    std::str::from_utf8(p.get(n).ok_or(Invalid)?).map_err(|_| Invalid)
}
fn word(n: Node<'_, '_>, tag: &str) -> bool {
    n.has_tag_name((W, tag))
}
fn read(bytes: &[u8]) -> Result<(LegalDocumentAst, Parts)> {
    let ast = parse("contract.docx", bytes)?;
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| Invalid)?;
    let mut parts = Parts::new();
    let mut names = HashSet::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|_| Invalid)?;
        let name = f.name().to_owned();
        let lower = name.to_ascii_lowercase();
        if !names.insert(lower.clone())
            || name.split('/').any(|s| matches!(s, "." | ".."))
            || lower.starts_with("_xmlsignatures/")
        {
            return Err(Invalid);
        }
        let mut b = vec![];
        let limit = f.size();
        f.by_ref()
            .take(limit + 1)
            .read_to_end(&mut b)
            .map_err(|_| Invalid)?;
        if b.len() as u64 != limit {
            return Err(Invalid);
        }
        if lower.ends_with(".xml") || lower.ends_with(".rels") {
            let s = std::str::from_utf8(&b).map_err(|_| Invalid)?;
            let d = xml(s)?;
            if d.descendants()
                .any(|x| word(x, "documentProtection") || word(x, "writeProtection"))
            {
                return Err(Protected);
            }
            if (name == TYPES || lower.ends_with(".rels"))
                && s.to_ascii_lowercase().contains("vbaproject")
            {
                return Err(Macro);
            }
        }
        parts.insert(name, b);
    }
    let d = xml(part(&parts, DOC)?)?;
    let root = d.root_element();
    if !word(root, "document")
        || root.lookup_namespace_uri(Some("w")) != Some(W)
        || !root.children().any(|x| word(x, "body"))
    {
        return Err(Invalid);
    }
    let types = xml(part(&parts, TYPES)?)?;
    if !types.root_element().has_tag_name((T,"Types"))||!types.descendants().any(|n|n.attribute("PartName")==Some("/word/document.xml")&&n.attribute("ContentType")==Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml")){return Err(Invalid)}
    let rel = xml(part(&parts, "_rels/.rels")?)?;
    if !rel.root_element().has_tag_name((R, "Relationships"))
        || !rel.descendants().any(|n| {
            n.attribute("Type") == Some(&format!("{O}/officeDocument"))
                && matches!(
                    n.attribute("Target"),
                    Some("word/document.xml" | "/word/document.xml")
                )
        })
    {
        return Err(Invalid);
    }
    if parts.contains_key(NOTES) && !word(xml(part(&parts, NOTES)?)?.root_element(), "comments") {
        return Err(Invalid);
    }
    Ok((ast, parts))
}
fn zip(p: Parts) -> Result<Vec<u8>> {
    package(p, None)
}
fn package(p: Parts, source: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut z = ZipWriter::new(Cursor::new(vec![]));
    if let Some(bytes) = source {
        // A distinct copy even when every requested edit is skipped.
        let original = ZipArchive::new(Cursor::new(bytes)).map_err(|_| Invalid)?;
        if original.comment().is_empty() {
            z.set_comment("LW redline v1");
        }
    }
    for (n, b) in p {
        z.start_file(n, SimpleFileOptions::default())
            .map_err(|_| Invalid)?;
        z.write_all(&b).map_err(|_| Invalid)?;
    }
    let out = z.finish().map_err(|_| Invalid)?.into_inner();
    if out.len() > MAX_FILE {
        return Err(FileLimit);
    }
    Ok(out)
}
fn append(s: &str, child: &str) -> Result<String> {
    let d = xml(s)?;
    let root = d.root_element();
    let r = root.range();
    let node = &s[r.clone()];
    let mut out = s.to_owned();
    if let Some(head) = node.strip_suffix("/>") {
        let tag = head[1..].split_whitespace().next().ok_or(Invalid)?;
        out.replace_range(r, &format!("{head}>{child}</{tag}>"));
    } else {
        let pos = r.start + node.rfind("</").ok_or(Invalid)?;
        out.insert_str(pos, child)
    }
    xml(&out)?;
    Ok(out)
}
fn add_comments(p: &mut Parts, body: &str) -> Result<()> {
    if body.is_empty() {
        return Ok(());
    }
    p.entry(NOTES.into())
        .or_insert_with(|| format!(r#"<w:comments xmlns:w="{W}"/>"#).into_bytes());
    let notes = append(part(p, NOTES)?, body)?;
    p.insert(NOTES.into(), notes.into_bytes());
    p.entry(REL.into())
        .or_insert_with(|| format!(r#"<Relationships xmlns="{R}"/>"#).into_bytes());
    let s = part(p, REL)?;
    let d = xml(s)?;
    if !d.root_element().has_tag_name((R, "Relationships")) {
        return Err(Invalid);
    }
    let mut ids = HashSet::new();
    let mut found = false;
    for n in d.root_element().children().filter(Node::is_element) {
        if !ids.insert(n.attribute("Id").ok_or(Invalid)?) {
            return Err(Invalid);
        }
        if n.attribute("Type") == Some(&format!("{O}/comments")) {
            if found
                || n.attribute("TargetMode") == Some("External")
                || !matches!(
                    n.attribute("Target"),
                    Some("comments.xml" | "/word/comments.xml")
                )
            {
                return Err(Invalid);
            }
            found = true;
        }
    }
    if !found {
        let mut id = 1;
        while ids.contains(format!("rId{id}").as_str()) {
            id += 1
        }
        let new = append(
            s,
            &format!(
                r#"<Relationship xmlns="{R}" Id="rId{id}" Type="{O}/comments" Target="comments.xml"/>"#
            ),
        )?;
        p.insert(REL.into(), new.into_bytes());
    }
    let s = part(p, TYPES)?;
    let d = xml(s)?;
    let ct = "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";
    if let Some(n) = d
        .descendants()
        .find(|n| n.attribute("PartName") == Some("/word/comments.xml"))
    {
        if n.attribute("ContentType") != Some(ct) {
            return Err(Invalid);
        }
    } else {
        let new = append(
            s,
            &format!(r#"<Override xmlns="{T}" PartName="/word/comments.xml" ContentType="{ct}"/>"#),
        )?;
        p.insert(TYPES.into(), new.into_bytes());
    }
    Ok(())
}
fn max_id(p: &Parts) -> Result<i64> {
    let mut max = 0;
    let mut comment_ids = HashSet::new();
    for key in [DOC, NOTES] {
        if !p.contains_key(key) {
            continue;
        }
        let d = xml(part(p, key)?)?;
        for n in d.descendants() {
            if let Some(id) = n.attribute((W, "id")) {
                let id = id.parse::<i64>().map_err(|_| Invalid)?;
                if word(n, "comment") && !comment_ids.insert(id) {
                    return Err(Invalid);
                }
                max = max.max(id)
            }
        }
    }
    if max > i32::MAX as i64 - 1000 {
        return Err(Invalid);
    }
    Ok(max)
}
fn locate(
    p: Node<'_, '_>,
    active: &str,
    e: &Edit,
) -> std::result::Result<(usize, usize, usize, usize), &'static str> {
    for n in p.ancestors().chain(p.descendants()) {
        match n.tag_name().name() {
            "sdt" | "sdtContent" => return Err("内容控件 w:sdt"),
            "txbxContent" | "drawing" | "pict" => return Err("文本框或浮动对象"),
            "rPrChange" | "pPrChange" | "moveFrom" | "moveTo" => {
                return Err("既有格式修订或移动范围");
            }
            "fldChar" | "instrText" | "fldSimple" => return Err("复杂域代码"),
            _ => (),
        }
    }
    if p.ancestors().filter(|&n| word(n, "tbl")).count() > 1
        || p.ancestors().filter(|&n| word(n, "tc")).any(|c| {
            c.children().filter(|&n| word(n, "tcPr")).any(|pr| {
                pr.descendants()
                    .any(|n| matches!(n.tag_name().name(), "gridSpan" | "vMerge" | "hMerge"))
            })
        })
    {
        return Err("合并或嵌套单元格");
    }
    let pos = active.find(&e.expected).ok_or("原文未命中")?;
    if active.rfind(&e.expected) != Some(pos) {
        return Err("原文多处命中，定位有歧义");
    }
    let mut offset = 0;
    for n in p.descendants().filter(Node::is_element) {
        if n.ancestors().any(|a| {
            matches!(
                a.tag_name().name(),
                "del" | "moveFrom" | "rPrChange" | "pPrChange"
            )
        }) {
            continue;
        }
        if matches!(n.tag_name().name(), "br" | "cr" | "tab") {
            offset += 1;
            continue;
        }
        if !word(n, "t") {
            continue;
        }
        let value = n.text().unwrap_or_default();
        if pos >= offset && pos + e.expected.len() <= offset + value.len() {
            let r = n.parent().ok_or("无法定位")?;
            if !word(r, "r")
                || r.parent() != Some(p)
                || r.lookup_namespace_uri(Some("w")) != Some(W)
                || r.children()
                    .filter(Node::is_element)
                    .any(|a| a != n && !word(a, "rPr"))
                || !value
                    .get(pos - offset..)
                    .is_some_and(|s| s.starts_with(&e.expected))
            {
                return Err("已有修订或复杂格式范围");
            }
            return Ok((r.range().start, r.range().end, pos - offset, pos));
        }
        offset += value.len()
    }
    Err("跨文本片段，无法安全修改")
}
fn clean(s: &str) -> bool {
    !s.chars()
        .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
}
pub fn export_docx_redline(bytes: &[u8], edits: &[Edit]) -> Result<Output> {
    if edits.is_empty() || edits.len() > 100 {
        return Err(TextLimit);
    }
    let (ast, mut parts) = read(bytes)?;
    let mut id = max_id(&parts)?;
    let original = part(&parts, DOC)?;
    let d = xml(original)?;
    let paras: Vec<_> = d
        .descendants()
        .filter(|&n| word(n, "p") && !n.ancestors().skip(1).any(|a| word(a, "p")))
        .collect();
    if paras.len() != ast.paragraphs.len() {
        return Err(Invalid);
    }
    // Word fields can begin and end in different paragraphs.
    let mut in_field = HashSet::new();
    let mut depth = 0usize;
    for (index, p) in paras.iter().enumerate() {
        if depth > 0 {
            in_field.insert(index);
        }
        for fld in p.descendants().filter(|n| word(*n, "fldChar")) {
            match fld.attribute((W, "fldCharType")) {
                Some("begin") => depth += 1,
                Some("end") => depth = depth.saturating_sub(1),
                _ => (),
            }
        }
    }
    let mut runs = Runs::new();
    let mut expected_changes = vec![];
    let mut skipped = vec![];
    let mut mdout = String::from(
        "# 法务条款修改对照表\n\n|条款及段落|操作|原文|建议修改|批注理由|结果|\n|---|---|---|---|---|---|\n",
    );
    for (i, e) in edits.iter().enumerate() {
        if e.expected.trim().is_empty()
            || e.clause_path.len() > 4096
            || !clean(&e.clause_path)
            || e.author.trim().is_empty()
            || e.author.len() > 256
            || e.comment.trim_end() != e.comment
            || !clean(&e.author)
            || [e.expected.as_str(), &e.replacement, &e.comment]
                .iter()
                .any(|s| s.len() > 8192 || !clean(&s.replace('\n', "")))
            || !e.utc.ends_with('Z')
            || time::OffsetDateTime::parse(&e.utc, &time::format_description::well_known::Rfc3339)
                .is_err()
            || match e.kind {
                ReplaceText => e.replacement.trim().is_empty() || e.replacement == e.expected,
                InsertAfter => e.replacement.trim().is_empty(),
                DeleteText => !e.replacement.is_empty(),
                AddCommentOnly => e.comment.trim().is_empty() || !e.replacement.is_empty(),
            }
        {
            return Err(Invalid);
        }
        let mut path = e.clause_path.as_str();
        let attempt = (|| {
            let l = &ast
                .paragraphs
                .get(e.paragraph_index as usize)
                .ok_or("段落不存在")?
                .locator;
            if !path.is_empty() && path != l.clause_path {
                return Err("条款路径已变化");
            }
            path = &l.clause_path;
            if in_field.contains(&(e.paragraph_index as usize)) {
                return Err("跨段复杂域代码");
            }
            let p = paras[e.paragraph_index as usize];
            let active = &ast.active_text[l.byte_start as usize..l.byte_end as usize];
            let (start, end, relative, offset) = locate(p, active, e)?;
            let items = runs.entry((start, end)).or_default();
            if items.iter().any(|(at, old)| {
                relative < at + old.expected.len() && *at < relative + e.expected.len()
            }) {
                return Err("与另一处修改重叠");
            }
            items.push((relative, e));
            let pos = l.byte_start as usize + offset;
            let change = match e.kind {
                ReplaceText => e.replacement.clone(),
                DeleteText => String::new(),
                InsertAfter => format!("{}{}", e.expected, e.replacement),
                AddCommentOnly => e.expected.clone(),
            };
            expected_changes.push((pos..pos + e.expected.len(), change));
            Ok(())
        })();
        let status = match attempt {
            Ok(()) => "已写入红线".into(),
            Err(reason) => {
                skipped.push(SkippedEdit {
                    index: i as u32,
                    reason: reason.into(),
                });
                format!("跳过 · {reason}")
            }
        };
        mdout.push_str(&format!(
            "|{} · 第 {} 段|{}|{}|{}|{}|{}|\n",
            md(path),
            e.paragraph_index as u64 + 1,
            match e.kind {
                ReplaceText => "替换",
                InsertAfter => "后插",
                DeleteText => "删除",
                AddCommentOnly => "仅批注",
            },
            md(&e.expected),
            md(&e.replacement),
            md(&e.comment),
            status
        ));
    }
    let mut xml_edits = vec![];
    let mut expanded = 0usize;
    let mut notes = String::new();
    let mut added = vec![];
    let mut note_ids = vec![];
    for ((start, end), mut items) in runs {
        let run = d
            .descendants()
            .find(|n| n.range() == (start..end) && word(*n, "r"))
            .ok_or(Invalid)?;
        let value = run
            .children()
            .find(|&n| word(n, "t"))
            .and_then(|n| n.text())
            .ok_or(Invalid)?;
        let props = run
            .children()
            .find(|&n| word(n, "rPr"))
            .map_or("", |n| &original[n.range()]);
        let head = &original[start..=start + original[start..end].find('>').ok_or(Invalid)?];
        let emit = |s: &str, del: bool| {
            if s.is_empty() {
                return String::new();
            }
            let tag = if del { "delText" } else { "t" };
            format!(
                r#"{head}{props}<w:{tag} xml:space="preserve">{}</w:{tag}></w:r>"#,
                esc(s)
            )
        };
        expanded += (props.len() + head.len()) * (3 * items.len() + 1);
        if expanded > MAX_FILE {
            return Err(TextLimit);
        }
        if !head.starts_with("<w:r") || props.contains("rPrChange") {
            return Err(Invalid);
        }
        let mut out = String::new();
        let mut cursor = 0;
        items.sort_by_key(|a| a.0);
        for (off, e) in items {
            out += &emit(&value[cursor..off], false);
            cursor = off + e.expected.len();
            let attr = format!(r#"w:author="{}" w:date="{}""#, esc(&e.author), esc(&e.utc));
            let comment = !e.comment.is_empty();
            let cid = if comment {
                id += 1;
                out += &format!(r#"<w:commentRangeStart w:id="{id}"/>"#);
                id
            } else {
                0
            };
            if matches!(e.kind, ReplaceText | DeleteText) {
                id += 1;
                out += &format!(
                    r#"<w:del w:id="{id}" {attr}>{}</w:del>"#,
                    emit(&e.expected, true)
                );
                added.push((false, e, e.expected.as_str()));
            } else {
                out += &emit(&e.expected, false)
            }
            if matches!(e.kind, ReplaceText | InsertAfter) {
                id += 1;
                out += &format!(
                    r#"<w:ins w:id="{id}" {attr}>{}</w:ins>"#,
                    emit(&e.replacement, false)
                );
                added.push((true, e, e.replacement.as_str()));
            }
            if comment {
                out += &format!(
                    r#"<w:commentRangeEnd w:id="{cid}"/><w:r><w:commentReference w:id="{cid}"/></w:r>"#
                );
                notes += &format!(
                    r#"<w:comment xmlns:w="{W}" w:id="{cid}" {attr}><w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p></w:comment>"#,
                    esc(&e.comment)
                );
                note_ids.push((cid.to_string(), e));
            }
        }
        out += &emit(&value[cursor..], false);
        if out.len() > MAX_FILE {
            return Err(FileLimit);
        }
        xml_edits.push((start..end, out));
    }
    let mut amended = original.to_string();
    for (r, s) in xml_edits.into_iter().rev() {
        amended.replace_range(r, &s);
        if amended.len() > MAX_FILE {
            return Err(FileLimit);
        }
    }
    parts.insert(DOC.into(), amended.into_bytes());
    add_comments(&mut parts, &notes)?;
    let docx = package(parts, Some(bytes))?;
    let (new, _) = read(&docx).map_err(|_| RoundTrip)?;
    let mut expected = ast.active_text.clone();
    expected_changes.sort_by_key(|x| x.0.start);
    for (r, s) in expected_changes.into_iter().rev() {
        expected.replace_range(r, &s)
    }
    if new.active_text != expected
        || new.baseline_text != ast.baseline_text
        || new.comments.len() != ast.comments.len() + note_ids.len()
        || ast.comments.iter().any(|c| {
            !new.comments
                .iter()
                .any(|n| n.id == c.id && n.author == c.author && n.body == c.body)
        })
        || note_ids.iter().any(|(id, e)| {
            !new.comments.iter().any(|n| {
                n.id == *id
                    && n.body == e.comment
                    && n.author == e.author
                    && n.anchor.paragraph_index == e.paragraph_index
            })
        })
    {
        return Err(RoundTrip);
    }
    for (ins, old, now) in [
        (true, &ast.insertions, &new.insertions),
        (false, &ast.deletions, &new.deletions),
    ] {
        let mut wanted: Vec<_> = old
            .iter()
            .map(|r| (&r.fragment, &r.author, &r.time, r.paragraph_index))
            .collect();
        for (kind, e, _) in &added {
            if *kind == ins {
                wanted.push((
                    if ins { &e.replacement } else { &e.expected },
                    &e.author,
                    &e.utc,
                    e.paragraph_index,
                ))
            }
        }
        let mut got: Vec<_> = now
            .iter()
            .map(|r| (&r.fragment, &r.author, &r.time, r.paragraph_index))
            .collect();
        got.sort();
        wanted.sort();
        if got != wanted {
            return Err(RoundTrip);
        }
    }
    Ok(Output {
        docx,
        markdown: mdout,
        skipped_edits: skipped,
    })
}

mod synthetic;
pub use synthetic::sample;
