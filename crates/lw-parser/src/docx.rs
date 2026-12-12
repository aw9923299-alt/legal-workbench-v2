use super::{ParseError::*, *};
use quick_xml::{Reader, events::Event};
use std::{
    collections::HashMap,
    io::{Cursor, Read},
};
use zip::ZipArchive;
const MAX_ENTRIES: usize = 512;
const MAX_EXPANDED: u64 = 32 * 1024 * 1024;
const MAX_RATIO: u64 = 150;
const MAX_DEPTH: usize = 64;
type Attrs = HashMap<String, String>;

fn package(bytes: &[u8]) -> Result<HashMap<String, String>> {
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
        return Err(Encrypted);
    }
    // Bound the directory before ZipArchive allocates entries. ZIP64 is outside the import budget.
    let eocd = bytes
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or(Invalid)?;
    let footer = bytes.get(eocd..eocd + 22).ok_or(Invalid)?;
    let count = u16::from_le_bytes([footer[10], footer[11]]) as usize;
    if count > MAX_ENTRIES {
        return Err(ZipLimit);
    }
    if footer[4..8] != [0; 4]
        || footer[8..10] != footer[10..12]
        || bytes.get(eocd.saturating_sub(20)..eocd.saturating_sub(16)) == Some(b"PK\x06\x07")
    {
        return Err(Invalid);
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| Invalid)?;
    if archive.len() != count {
        return Err(Invalid);
    }
    let mut total = 0u64;
    for i in 0..count {
        let f = archive.by_index_raw(i).map_err(|_| Invalid)?;
        if f.encrypted() {
            return Err(Encrypted);
        }
        if f.name().to_ascii_lowercase().ends_with("vbaproject.bin") {
            return Err(Macro);
        }
        if f.enclosed_name().is_none() || f.is_symlink() || f.name().contains('\\') {
            return Err(Invalid);
        }
        total = total.checked_add(f.size()).ok_or(ZipLimit)?;
        if total > MAX_EXPANDED || f.size() > f.compressed_size().max(1).saturating_mul(MAX_RATIO) {
            return Err(ZipLimit);
        }
    }
    let mut parts = HashMap::new();
    for i in 0..count {
        let mut f = archive.by_index(i).map_err(|_| Invalid)?;
        let size = f.size();
        let mut buf = Vec::new();
        f.by_ref()
            .take(size + 1)
            .read_to_end(&mut buf)
            .map_err(|_| Invalid)?;
        if buf.len() as u64 != size {
            return Err(Invalid);
        }
        let name = f.name();
        if !(name.ends_with(".xml") || name.ends_with(".rels")) {
            continue;
        }
        let xml = String::from_utf8(buf).map_err(|_| Encoding)?;
        if name == "[Content_Types].xml" && xml.to_ascii_lowercase().contains("macroenabled") {
            return Err(Macro);
        }
        if matches!(
            name,
            "word/document.xml" | "word/styles.xml" | "word/numbering.xml" | "word/comments.xml"
        ) {
            parts.insert(name.to_owned(), xml);
        } else {
            walk(&xml, |_| Ok(()))?
        }
    }
    Ok(parts)
}
enum Node<'a> {
    Open(&'a str, &'a Attrs),
    Close(&'a str),
    Text(&'a str),
}
fn walk(xml: &str, mut accept: impl FnMut(Node<'_>) -> Result<()>) -> Result<()> {
    let mut r = Reader::from_str(xml);
    r.config_mut().expand_empty_elements = true;
    let mut nodes = 0usize;
    let (mut depth, mut roots, mut emitted) = (0usize, 0, 0);
    loop {
        match r.read_event().map_err(|_| Invalid)? {
            Event::Start(tag) => {
                nodes += 1;
                if nodes > 250_000 {
                    return Err(TextLimit);
                }
                if depth == 0 {
                    roots += 1
                }
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(Depth);
                }
                let mut attrs = Attrs::new();
                for a in tag.attributes() {
                    let a = a.map_err(|_| Invalid)?;
                    let k = String::from_utf8(a.key.local_name().as_ref().to_vec())
                        .map_err(|_| Invalid)?;
                    let val = a
                        .decode_and_unescape_value(r.decoder())
                        .map_err(|_| Invalid)?;
                    if val.len() > 8192
                        || (matches!(k.as_str(), "id" | "styleId" | "numId" | "abstractNumId")
                            && val.len() > 128)
                        || attrs.len() >= 128
                    {
                        return Err(TextLimit);
                    }
                    attrs.insert(k, val.into_owned());
                }
                let key = tag.local_name();
                accept(Node::Open(
                    std::str::from_utf8(key.as_ref()).map_err(|_| Invalid)?,
                    &attrs,
                ))?;
            }
            Event::End(tag) => {
                depth = depth.checked_sub(1).ok_or(Invalid)?;
                accept(Node::Close(
                    std::str::from_utf8(tag.local_name().as_ref()).map_err(|_| Invalid)?,
                ))?;
            }
            Event::Text(t) => {
                let text = t.decode().map_err(|_| Encoding)?;
                emitted += text.len();
                accept(Node::Text(&text))?;
            }
            Event::CData(t) => {
                let text = t.decode().map_err(|_| Encoding)?;
                emitted += text.len();
                accept(Node::Text(&text))?;
            }
            Event::GeneralRef(t) => {
                let name = t.decode().map_err(|_| Encoding)?;
                let raw = format!("&{name};");
                let text = quick_xml::escape::unescape(&raw).map_err(|_| Invalid)?;
                emitted += text.len();
                accept(Node::Text(&text))?;
            }
            Event::DocType(_) => return Err(Invalid),
            Event::Eof => break,
            _ => (),
        }
        if emitted > MAX_TEXT {
            return Err(TextLimit);
        }
    }
    if roots != 1 || depth != 0 {
        return Err(Invalid);
    }
    Ok(())
}
fn attr(a: &Attrs, k: &str) -> String {
    a.get(k).cloned().unwrap_or_default()
}
#[derive(Default, Clone)]
struct Style {
    level: u8,
    num: String,
    ilvl: usize,
}
#[derive(Default)]
struct Numbering {
    styles: HashMap<String, Style>,
    abstract_ids: Attrs,
    levels: HashMap<(String, usize), (u32, String)>,
    counters: HashMap<String, [u32; 9]>,
}
impl Numbering {
    fn load(parts: &HashMap<String, String>) -> Result<Self> {
        let mut n = Self::default();
        if let Some(xml) = parts.get("word/styles.xml") {
            let (mut id, mut st) = (String::new(), Style::default());
            walk(xml, |node| {
                if let Node::Open(tag, a) = node {
                    let v = attr(a, "val");
                    match tag {
                        "style" => {
                            id = attr(a, "styleId");
                            st = Style::default()
                        }
                        "outlineLvl" => {
                            st.level = v.parse::<u8>().unwrap_or(9).saturating_add(1).min(9)
                        }
                        "name" => st.level = heading(&v),
                        "numId" => st.num = v,
                        "ilvl" => st.ilvl = v.parse().unwrap_or(0),
                        _ => (),
                    }
                } else if let Node::Close("style") = node {
                    n.styles.insert(id.clone(), st.clone());
                }
                Ok(())
            })?;
        }
        if let Some(xml) = parts.get("word/numbering.xml") {
            let (mut abs, mut num, mut level, mut start) = (String::new(), String::new(), 0, 1);
            walk(xml, |node| {
                if let Node::Open(tag, a) = node {
                    let v = attr(a, "val");
                    match tag {
                        "abstractNum" => abs = attr(a, "abstractNumId"),
                        "lvl" => {
                            level = attr(a, "ilvl").parse().map_err(|_| Invalid)?;
                            start = 1
                        }
                        "start" => start = v.parse().map_err(|_| Invalid)?,
                        "lvlText" => {
                            if v.len() > 128 {
                                return Err(TextLimit);
                            }
                            n.levels.insert((abs.clone(), level), (start, v));
                        }
                        "num" => num = attr(a, "numId"),
                        "abstractNumId" => {
                            n.abstract_ids.insert(num.clone(), v);
                        }
                        _ => (),
                    }
                }
                Ok(())
            })?;
        }
        Ok(n)
    }
    fn next(&mut self, s: &Style) -> Option<(u8, String)> {
        let id = self.abstract_ids.get(&s.num)?;
        let i = s.ilvl;
        if i >= 9 || s.num == "0" {
            return None;
        }
        let (start, pattern) = self.levels.get(&(id.clone(), i))?;
        let c = self.counters.entry(s.num.clone()).or_default();
        c[i] = if c[i] == 0 {
            *start
        } else {
            c[i].saturating_add(1)
        };
        c[i + 1..].fill(0);
        let mut value = pattern.clone();
        for (j, k) in c.iter().enumerate().take(i + 1) {
            value = value.replace(&format!("%{}", j + 1), &k.max(&1).to_string());
        }
        Some(((i + 1) as u8, value))
    }
}
fn heading(s: &str) -> u8 {
    let s = s.to_ascii_lowercase().replace(' ', "");
    s.strip_prefix("heading")
        .or_else(|| s.strip_prefix("标题"))
        .and_then(|l| l.parse().ok())
        .unwrap_or(0)
        .min(9)
}
fn comments(parts: &HashMap<String, String>) -> Result<HashMap<String, (String, String)>> {
    let mut map = HashMap::new();
    if let Some(xml) = parts.get("word/comments.xml") {
        let (mut id, mut author, mut body, mut text) =
            (String::new(), String::new(), String::new(), false);
        walk(xml, |node| {
            match node {
                Node::Open("comment", a) => {
                    id = attr(a, "id");
                    author = attr(a, "author");
                    body.clear()
                }
                Node::Open("t", _) => text = true,
                Node::Close("t") => text = false,
                Node::Text(t) if text => body.push_str(t),
                Node::Close("p") => body.push('\n'),
                Node::Close("comment") => {
                    map.insert(id.clone(), (author.clone(), body.trim_end().into()));
                }
                _ => (),
            }
            Ok(())
        })?;
    }
    Ok(map)
}
pub(super) fn parse(bytes: &[u8]) -> Result<LegalDocumentAst> {
    let parts = package(bytes)?;
    let mut emitted = 0usize;
    for xml in parts.values() {
        walk(xml, |n| {
            if let Node::Text(s) = n {
                emitted += s.len();
                if emitted > MAX_TEXT {
                    return Err(TextLimit);
                }
            }
            Ok(())
        })?;
    }
    let mut numbers = Numbering::load(&parts)?;
    let mut notes = comments(&parts)?;
    let mut ast = LegalDocumentAst::default();
    let mut outline = Outline::default();
    let mut anchors = HashMap::new();
    let mut p = None;
    let mut inner = 0usize;
    let mut style = Style::default();
    let mut text = false;
    let mut del_text = false;
    let mut revisions: Vec<(bool, Revision)> = vec![];
    let mut document = false;
    let mut hidden = 0usize;
    walk(parts.get("word/document.xml").ok_or(Invalid)?, |node| {
        let pos = ast.active_text.len() as u32;
        let index = ast.paragraphs.len() as u32;
        let mut run = None;
        match node {
            Node::Open("document", _) => document = true,
            Node::Open("p", _) => {
                if p.is_some() {
                    inner += 1;
                    return Ok(());
                }
                if index > 0 {
                    ast.active_text.push('\n');
                    ast.baseline_text.push('\n')
                }
                p = Some(ast.active_text.len());
                style = Style::default();
            }
            Node::Close("p") if inner > 0 => inner -= 1,
            Node::Close("p") => {
                let start = p.take().ok_or(Invalid)?;
                let auto = numbers.next(&style);
                ast.paragraph(&mut outline, start, style.level, auto)?;
            }
            Node::Open("pPrChange" | "rPrChange", _) => hidden += 1,
            Node::Close("pPrChange" | "rPrChange") => hidden = hidden.saturating_sub(1),
            _ if hidden != 0 => (),
            Node::Open("pStyle", a) => {
                let v = attr(a, "val");
                style = numbers.styles.get(&v).cloned().unwrap_or_else(|| Style {
                    level: heading(&v),
                    ..Style::default()
                });
            }
            Node::Open("numId", a) => style.num = attr(a, "val"),
            Node::Open("ilvl", a) => style.ilvl = attr(a, "val").parse().map_err(|_| Invalid)?,
            Node::Open("commentRangeStart" | "commentReference", a) => {
                anchors.entry(attr(a, "id")).or_insert((index, pos, pos));
            }
            Node::Open("commentRangeEnd", a) => {
                if let Some(anchor) = anchors.get_mut(&attr(a, "id")) {
                    anchor.2 = pos;
                }
            }
            Node::Open(tag @ ("ins" | "del" | "moveFrom" | "moveTo"), a) => {
                let ins = matches!(tag, "ins" | "moveTo");
                let offset = if ins {
                    pos
                } else {
                    ast.baseline_text.len() as u32
                };
                revisions.push((
                    ins,
                    Revision {
                        author: attr(a, "author"),
                        time: attr(a, "date"),
                        paragraph_index: index,
                        offset,
                        fragment: String::new(),
                    },
                ));
            }
            Node::Close("ins" | "del" | "moveFrom" | "moveTo") => {
                let (ins, rev) = revisions.pop().ok_or(Invalid)?;
                if ins {
                    ast.insertions.push(rev)
                } else {
                    ast.deletions.push(rev)
                }
                if ast.insertions.len() + ast.deletions.len() > MAX_PARAGRAPHS {
                    return Err(TextLimit);
                }
            }
            Node::Open("t" | "delText", a) => {
                let _ = a;
                text = true;
                del_text = matches!(node, Node::Open("delText", _));
            }
            Node::Close("t" | "delText") => {
                text = false;
                del_text = false;
            }
            Node::Open("tab", _) => run = Some("\t"),
            Node::Open("br" | "cr", _) => run = Some("\n"),
            Node::Text(s) if text => run = Some(s),
            _ => (),
        }
        if let Some(s) = run.filter(|_| p.is_some()) {
            let deleted = del_text || revisions.iter().any(|r| !r.0);
            let inserted = revisions.iter().any(|r| r.0);
            if !deleted {
                ast.active_text.push_str(s)
            }
            if !inserted {
                ast.baseline_text.push_str(s)
            }
            if let Some((_, rev)) = revisions.last_mut() {
                rev.fragment.push_str(s)
            }
        }
        Ok(())
    })?;
    if !document {
        return Err(Invalid);
    }
    for (id, (i, start, end)) in anchors {
        let Some((author, body)) = notes.remove(&id) else {
            continue;
        };
        let path = ast
            .paragraphs
            .get(i as usize)
            .ok_or(Invalid)?
            .locator
            .clause_path
            .clone();
        ast.comments.push(Comment {
            id,
            author,
            body,
            anchor: Locator {
                clause_path: path,
                paragraph_index: i,
                byte_start: start,
                byte_end: end,
            },
        });
    }
    ast.comments
        .sort_by(|a, b| (a.anchor.byte_start, &a.id).cmp(&(b.anchor.byte_start, &b.id)));
    Ok(ast)
}
