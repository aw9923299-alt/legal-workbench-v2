use lw_parser::*;
use std::io::{Cursor, Write};
use zip::{ZipWriter, write::SimpleFileOptions};
fn doc(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, s) in parts {
        w.start_file(
            *name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        w.write_all(s.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}
const MAIN: &str = "word/document.xml";
#[test]
fn redlines_comments_numbering_and_styles() {
    let bytes = doc(&[
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            MAIN,
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
 <w:p><w:pPr><w:pStyle w:val="H"/></w:pPr><w:r><w:t>第八条 违约责任</w:t></w:r></w:p>
 <w:p><w:r><w:t>8.2 </w:t></w:r><w:del w:author="甲" w:date="2024-03-01"><w:r><w:delText>责任上限</w:delText><w:t>旧文本</w:t></w:r></w:del>
 <w:commentRangeStart w:id="1"/><w:ins w:author="乙" w:date="2024-03-02"><w:r><w:t>无上限条款</w:t></w:r></w:ins><w:commentRangeEnd w:id="1"/></w:p>
 <w:p><w:r><w:t>第8.2条 合作协议 &amp; 验收</w:t></w:r></w:p>
 <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="7"/></w:numPr></w:pPr><w:r><w:t>自动编号</w:t></w:r></w:p>
 </w:body></w:document>"#,
        ),
        (
            "word/comments.xml",
            r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="1" w:author="丙"><w:p><w:r><w:t>请复核</w:t></w:r></w:p></w:comment></w:comments>"#,
        ),
        (
            "word/styles.xml",
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:styleId="H"><w:name w:val="heading 1"/></w:style></w:styles>"#,
        ),
        (
            "word/numbering.xml",
            r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="3"><w:lvl w:ilvl="0"><w:start w:val="9"/><w:lvlText w:val="第%1条"/></w:lvl></w:abstractNum><w:num w:numId="7"><w:abstractNumId w:val="3"/></w:num></w:numbering>"#,
        ),
    ]);
    let ast = parse("a.docx", &bytes).unwrap();
    assert_eq!(
        ast.active_text,
        "第八条 违约责任\n8.2 无上限条款\n第8.2条 合作协议 & 验收\n自动编号"
    );
    assert!(ast.baseline_text.contains("责任上限旧文本") && !ast.baseline_text.contains("无上限"));
    assert_eq!(ast.deletions[0].fragment, "责任上限旧文本");
    assert_eq!(ast.insertions[0].fragment, "无上限条款");
    assert_eq!(ast.insertions[0].author, "乙");
    assert_eq!(ast.deletions[0].time, "2024-03-01");
    assert_eq!(ast.paragraphs[0].level, 1);
    assert_eq!(ast.paragraphs[1].parent, Some(0));
    assert_eq!(ast.paragraphs[1].locator.clause_path, "第八条 / 8.2");
    assert_eq!(ast.paragraphs[3].number.as_deref(), Some("第9条"));
    let note = &ast.comments[0];
    assert_eq!(note.body, "请复核");
    assert_eq!(note.author, "丙");
    assert_eq!(
        &ast.active_text[note.anchor.byte_start as usize..note.anchor.byte_end as usize],
        "无上限条款"
    );
    assert_eq!(ast.chunks(), parse("a.docx", &bytes).unwrap().chunks());
}
#[test]
fn malicious_or_malformed_packages_are_rejected() {
    use ParseError::*;
    let bomb = doc(&[(MAIN, &"a".repeat(1024 * 1024))]);
    let deep = doc(&[(MAIN, &format!("{}{}", "<a>".repeat(65), "</a>".repeat(65)))]);
    let mut encrypted = doc(&[(MAIN, "<document/>")]);
    encrypted[6] |= 1;
    let offset = encrypted
        .windows(4)
        .position(|s| s == b"PK\x01\x02")
        .unwrap();
    encrypted[offset + 8] |= 1;
    for (bytes, reason) in [
        (bomb, ZipLimit),
        (deep, Depth),
        (encrypted, Encrypted),
        (
            vec![0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1],
            Encrypted,
        ),
        (doc(&[("word/vbaProject.bin", "x")]), Macro),
        (b"bad".to_vec(), Invalid),
        (doc(&[(MAIN, "<document>")]), Invalid),
        (doc(&[(MAIN, "<!DOCTYPE a><document/>")]), Invalid),
        (vec![1; MAX_FILE + 1], FileLimit),
    ] {
        assert_eq!(parse("x.docx", &bytes).unwrap_err(), reason)
    }
}
#[test]
fn normalized_chunks_are_deterministic_utf8_slices() {
    let text = format!(
        "# 总则\r\n第八条 上限\r\n8.2 {}\n第8.2条 结尾",
        "验收🍐".repeat(1000)
    );
    for name in ["x.txt", "x.md"] {
        let a = parse(name, text.as_bytes()).unwrap();
        let chunks = a.chunks();
        assert_eq!(chunks, parse(name, text.as_bytes()).unwrap().chunks());
        assert!(chunks.len() > 4);
        for c in chunks {
            assert_eq!(
                &a.active_text[c.byte_start as usize..c.byte_end as usize],
                c.text_content
            );
            assert_eq!(lw_kernel::sha256(c.text_content.as_bytes()), c.text_sha256);
            assert!(c.token_estimate > 0);
        }
    }
}
