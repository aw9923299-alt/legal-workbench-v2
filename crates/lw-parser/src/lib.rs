//! Bounded, deterministic import. Offsets address the LF-normalized active projection.
#![forbid(unsafe_code)]
mod diff;
mod docx;
pub mod intake;
pub use diff::*;
pub mod redline;
use lw_kernel::sha256;
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;
use thiserror::Error;

pub const MAX_FILE: usize = 12 * 1024 * 1024;
const MAX_TEXT: usize = 4 * 1024 * 1024;
const MAX_PARAGRAPHS: usize = 25_000;
const CHUNK_BYTES: usize = 2048;
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    #[error("unsupported_format")]
    Unsupported,
    #[error("encrypted_docx")]
    Encrypted,
    #[error("macro_docx")]
    Macro,
    #[error("protected_docx")]
    Protected,
    #[error("roundtrip_failed")]
    RoundTrip,
    #[error("invalid_docx")]
    Invalid,
    #[error("file_limit")]
    FileLimit,
    #[error("zip_limit")]
    ZipLimit,
    #[error("xml_depth")]
    Depth,
    #[error("text_limit")]
    TextLimit,
    #[error("invalid_utf8")]
    Encoding,
    #[error("empty_document")]
    Empty,
}
type Result<T> = std::result::Result<T, ParseError>;
#[derive(Debug, Serialize, PartialEq, Eq, Clone)]
pub struct Locator {
    pub clause_path: String,
    pub paragraph_index: u32,
    pub byte_start: u32,
    pub byte_end: u32,
}
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Paragraph {
    pub locator: Locator,
    pub level: u8,
    pub parent: Option<u32>,
    pub number: Option<String>,
}
#[derive(Default, Debug, Serialize, PartialEq, Eq)]
pub struct Revision {
    pub author: String,
    pub time: String,
    pub fragment: String,
    pub paragraph_index: u32,
    pub offset: u32,
}
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Comment {
    pub id: String,
    pub author: String,
    pub body: String,
    pub anchor: Locator,
}
#[derive(Default, Debug, Serialize, PartialEq, Eq)]
pub struct LegalDocumentAst {
    pub baseline_text: String,
    pub active_text: String,
    pub paragraphs: Vec<Paragraph>,
    pub insertions: Vec<Revision>,
    pub deletions: Vec<Revision>,
    pub comments: Vec<Comment>,
}
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ParsedChunk {
    pub clause_path: String,
    pub paragraph_index: u32,
    pub byte_start: u32,
    pub byte_end: u32,
    pub text_content: String,
    pub text_sha256: [u8; 32],
    pub token_estimate: u32,
    pub locator_json: String,
}
#[derive(Default)]
struct Outline(Vec<(u8, u32, String)>);
static CLAUSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(第\s*[一二三四五六七八九十百千万零〇两0-9. ]{1,30}\s*[章节条款]|[0-9]{1,6}(?:\.[0-9]{1,6}){1,6})").unwrap()
});
impl LegalDocumentAst {
    fn paragraph(
        &mut self,
        outline: &mut Outline,
        start: usize,
        style: u8,
        auto: Option<(u8, String)>,
    ) -> Result<()> {
        let i = self.paragraphs.len() as u32;
        if i >= MAX_PARAGRAPHS as u32
            || self.active_text.len() > MAX_TEXT
            || self.baseline_text.len() > MAX_TEXT
        {
            return Err(ParseError::TextLimit);
        }
        let line = &self.active_text[start..];
        let prefix = line.bytes().take_while(|&b| b == b'#').count();
        let md = if (1..=6).contains(&prefix) && line[prefix..].starts_with(' ') {
            prefix as u8
        } else {
            0
        };
        let content = line[if md > 0 { prefix } else { 0 }..].trim();
        let explicit = CLAUSE
            .find(content)
            .map(|m| m.as_str().split_whitespace().collect::<String>());
        let number = explicit
            .clone()
            .or_else(|| auto.as_ref().map(|v| v.1.clone()));
        let level = if style > 0 {
            style
        } else if md > 0 {
            md
        } else if let Some((l, _)) = &auto {
            *l
        } else if let Some(n) = &explicit {
            if n.ends_with('章') {
                1
            } else {
                2 + n.matches('.').count() as u8
            }
        } else {
            0
        };
        if level > 0 {
            while outline.0.last().is_some_and(|p| p.0 >= level) {
                outline.0.pop();
            }
        }
        let parent = outline.0.last().map(|p| p.1);
        if level > 0 {
            let label = number
                .clone()
                .unwrap_or_else(|| content.chars().take(64).collect());
            outline.0.push((level, i, label));
        }
        let path = outline
            .0
            .iter()
            .map(|p| p.2.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        if path.len() > 1024 {
            return Err(ParseError::TextLimit);
        }
        self.paragraphs.push(Paragraph {
            locator: Locator {
                paragraph_index: i,
                clause_path: path,
                byte_start: start as u32,
                byte_end: self.active_text.len() as u32,
            },
            level,
            parent,
            number,
        });
        Ok(())
    }
    pub fn chunks(&self) -> Vec<ParsedChunk> {
        let mut chunks = vec![];
        for p in &self.paragraphs {
            let loc = &p.locator;
            let mut start = loc.byte_start as usize;
            let end = loc.byte_end as usize;
            if self.active_text[start..end].trim().is_empty() {
                continue;
            }
            while start < end {
                let mut stop = (start + CHUNK_BYTES).min(end);
                while !self.active_text.is_char_boundary(stop) {
                    stop -= 1
                }
                let text = &self.active_text[start..stop];
                {
                    let segment = Locator {
                        byte_start: start as u32,
                        byte_end: stop as u32,
                        ..loc.clone()
                    };
                    chunks.push(ParsedChunk {
                        clause_path: loc.clause_path.clone(),
                        paragraph_index: loc.paragraph_index,
                        byte_start: segment.byte_start,
                        byte_end: segment.byte_end,
                        text_content: text.into(),
                        text_sha256: sha256(text.as_bytes()),
                        token_estimate: text.len().div_ceil(4) as u32,
                        locator_json: serde_json::to_string(&segment).expect("plain locator"),
                    });
                }
                start = stop;
            }
        }
        chunks
    }
}
pub fn parse(filename: &str, bytes: &[u8]) -> Result<LegalDocumentAst> {
    if bytes.len() > MAX_FILE {
        return Err(ParseError::FileLimit);
    }
    let ext = filename
        .rsplit_once('.')
        .ok_or(ParseError::Unsupported)?
        .1
        .to_ascii_lowercase();
    let result = match ext.as_str() {
        "docx" => docx::parse(bytes)?,
        "md" | "txt" => {
            if bytes.len() > MAX_TEXT {
                return Err(ParseError::TextLimit);
            }
            let text = std::str::from_utf8(bytes)
                .map_err(|_| ParseError::Encoding)?
                .trim_start_matches('\u{feff}')
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            if text.contains('\0') {
                return Err(ParseError::Encoding);
            }
            let mut ast = LegalDocumentAst::default();
            let mut outline = Outline::default();
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    ast.active_text.push('\n')
                }
                let start = ast.active_text.len();
                ast.active_text.push_str(line);
                ast.paragraph(&mut outline, start, 0, None)?;
            }
            ast.baseline_text = text;
            ast
        }
        _ => return Err(ParseError::Unsupported),
    };
    if result.active_text.trim().is_empty() {
        return Err(ParseError::Empty);
    }
    Ok(result)
}

pub const MAX_VISUAL: usize = 25 * 1024 * 1024;
pub fn visual(name: &str) -> bool {
    matches!(
        name.rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "pdf" | "jpg" | "jpeg" | "png" | "heic"
    )
}
pub fn visual_chunks(pages: &[lw_kernel::VisualPage]) -> Result<Vec<ParsedChunk>> {
    if pages.is_empty() || pages.len() > 200 {
        return Err(ParseError::FileLimit);
    }
    let mut doc = LegalDocumentAst::default();
    let mut points = vec![];
    for (i, page) in pages.iter().enumerate() {
        for l in &page.lines {
            if l.bboxes.is_empty()
                || l.bboxes.iter().any(|b| {
                    !(b.x >= 0.
                        && b.y >= 0.
                        && b.w > 0.
                        && b.h > 0.
                        && b.x + b.w <= 1.000001
                        && b.y + b.h <= 1.000001)
                })
            {
                return Err(ParseError::Invalid);
            }
            let start = doc.active_text.len();
            if start + l.text.len() > MAX_TEXT || points.len() >= MAX_PARAGRAPHS {
                return Err(ParseError::TextLimit);
            }
            doc.active_text.push_str(&l.text);
            doc.paragraphs.push(Paragraph {
                locator: Locator {
                    clause_path: format!("第 {} 页", i + 1),
                    paragraph_index: points.len() as u32,
                    byte_start: start as u32,
                    byte_end: doc.active_text.len() as u32,
                },
                level: 0,
                number: None,
                parent: None,
            });
            doc.active_text.push('\n');
            points.push((i, page, l));
        }
    }
    let mut chunks = doc.chunks();
    for c in &mut chunks {
        let (i, p, l) = points[c.paragraph_index as usize];
        let mut v: serde_json::Value =
            serde_json::from_str(&c.locator_json).map_err(|_| ParseError::Invalid)?;
        v["bboxes"] = serde_json::json!(l.bboxes);
        v["extraction_kind"] = serde_json::json!(p.extraction_kind);
        v["page_index"] = serde_json::json!(i);
        v["low_confidence"] = serde_json::json!(p.low_confidence);
        c.locator_json = v.to_string();
    }
    Ok(chunks)
}
