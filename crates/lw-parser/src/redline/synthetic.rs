//! Synthetic, self-contained OOXML for release probes and deterministic simulations.
use super::*;
/// Return the original document and an edit for each supported operation plus a risky control.
pub fn sample() -> (Vec<u8>, Vec<Edit>) {
    let mut p = Parts::new();
    let types = format!(
        r#"<Types xmlns="{T}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>"#
    );
    p.insert(TYPES.into(), types.into_bytes());
    p.insert("_rels/.rels".into(),format!(r#"<Relationships xmlns="{R}"><Relationship Id="rId1" Type="{O}/officeDocument" Target="word/document.xml"/></Relationships>"#).into_bytes());
    p.insert(REL.into(),format!(r#"<Relationships xmlns="{R}"><Relationship Id="rId1" Type="{O}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{O}/numbering" Target="numbering.xml"/><Relationship Id="rId3" Type="{O}/header" Target="header1.xml"/></Relationships>"#).into_bytes());
    for (name, body) in [
        ("styles", "<w:styles"),
        ("numbering", "<w:numbering"),
        ("header1", "<w:hdr"),
    ] {
        p.insert(
            format!("word/{name}.xml"),
            format!(r#"{body} xmlns:w="{W}"/>"#).into_bytes(),
        );
    }
    p.insert(DOC.into(),format!(r#"<w:document xmlns:w="{W}" xmlns:r="{O}"><w:body>
 <w:p><w:commentRangeStart w:id="15"/><w:del w:id="7" w:author="对方"><w:r><w:delText>原版本</w:delText></w:r></w:del><w:ins w:id="9" w:author="对方"><w:r><w:t>合成合同</w:t></w:r></w:ins><w:commentRangeEnd w:id="15"/><w:r><w:commentReference w:id="15"/></w:r></w:p>
 <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>第八条 责任上限为全部价款。</w:t></w:r></w:p>
 <w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>验收通过后支付。</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
 <w:sdt><w:sdtPr><w:id w:val="87"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>保密控件</w:t></w:r></w:p></w:sdtContent></w:sdt>
 <w:p><w:r><w:t>另付管理费及附加费。</w:t></w:r></w:p>
 <w:sectPr><w:headerReference w:type="default" r:id="rId3"/></w:sectPr></w:body></w:document>"#).into_bytes());
    add_comments(&mut p,r#"<w:comment w:id="15" w:author="对方"><w:p><w:r><w:t>原批注</w:t></w:r></w:p></w:comment>"#).unwrap();
    let edits = [
        (1, ReplaceText, "全部价款", "已付款项"),
        (2, InsertAfter, "验收通过", "且收到发票"),
        (3, DeleteText, "保密控件", ""),
        (4, DeleteText, "及附加费", ""),
        (4, AddCommentOnly, "管理费", ""),
    ]
    .into_iter()
    .map(|(paragraph_index, kind, s, t)| Edit {
        paragraph_index,
        kind,
        clause_path: "第八条".into(),
        expected: s.into(),
        replacement: t.into(),
        comment: "合成理由 & 复核".into(),
        author: "法务".into(),
        utc: "2026-12-13T00:00:00Z".into(),
    })
    .collect();
    (zip(p).unwrap(), edits)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_revisions_media_and_styles() {
        let (b, e) = sample();
        let (_, mut p) = read(&b).unwrap();
        p.insert("word/media/test.png".into(), vec![0, 2, 88, 255]);
        let original = zip(p.clone()).unwrap();
        let out = export_docx_redline(&original, &e).unwrap();
        assert_eq!(out.skipped_edits.len(), 1);
        assert!(out.markdown.contains("w:sdt"));
        let (a, n) = read(&out.docx).unwrap();
        for (name, data) in &p {
            if name != DOC && name != NOTES {
                assert_eq!(n.get(name), Some(data))
            }
        }
        assert_eq!(
            (a.insertions.len(), a.deletions.len(), a.comments.len()),
            (3, 3, 5)
        );
        assert!(a.active_text.contains("验收通过且收到发票"));
        assert_eq!(max_id(&n).unwrap(), 23);
    }
    #[test]
    fn comments_part_created_and_ambiguity_skipped() {
        let (b, mut e) = sample();
        let (_, mut p) = read(&b).unwrap();
        for name in [NOTES, REL] {
            p.remove(name);
        }
        p.insert(DOC.into(),format!(r#"<w:document xmlns:w="{W}"><w:body><w:p><w:r><w:t>甲甲乙</w:t></w:r></w:p></w:body></w:document>"#).into_bytes());
        let ct = part(&p, TYPES).unwrap();
        let i = ct.rfind("<Override").unwrap();
        p.insert(TYPES.into(), format!("{}</Types>", &ct[..i]).into_bytes());
        e.truncate(2);
        for x in &mut e {
            x.paragraph_index = 0;
            x.clause_path.clear()
        }
        e[0].expected = "甲".into();
        e[1].expected = "乙".into();
        let o = export_docx_redline(&zip(p).unwrap(), &e).unwrap();
        assert_eq!(o.skipped_edits.len(), 1);
        let (a, n) = read(&o.docx).unwrap();
        assert_eq!(a.comments.len(), 1);
        assert!(
            part(&n, TYPES).unwrap().contains("comments.xml")
                && part(&n, REL).unwrap().contains("comments.xml")
        );
    }
    #[test]
    fn all_skipped_is_still_a_separate_copy() {
        let (original, edits) = sample();
        let out = export_docx_redline(&original, &edits[2..3]).unwrap();
        assert_ne!(out.docx, original);
        assert_eq!(out.skipped_edits.len(), 1);
        assert_eq!(read(&out.docx).unwrap().1, read(&original).unwrap().1);
    }
    #[test]
    fn reject_encrypted_macro_protection() {
        let (b, e) = sample();
        let (_, mut p) = read(&b).unwrap();
        assert!(matches!(
            export_docx_redline(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1], &e),
            Err(Encrypted)
        ));
        p.insert(
            "word/settings.xml".into(),
            format!(r#"<w:settings xmlns:w="{W}"><w:documentProtection/></w:settings>"#)
                .into_bytes(),
        );
        assert!(matches!(
            export_docx_redline(&zip(p.clone()).unwrap(), &e),
            Err(Protected)
        ));
        p.insert("word/vbaProject.bin".into(), vec![]);
        assert!(matches!(
            export_docx_redline(&zip(p).unwrap(), &e),
            Err(Macro)
        ));
    }
}
