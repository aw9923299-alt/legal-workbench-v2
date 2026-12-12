use super::*;
use lw_kernel::{ClauseEditProposal, DiffLine, PendingEdit, SourceParagraph};
use std::collections::BTreeMap;

pub fn paragraphs(ast: &LegalDocumentAst) -> Vec<SourceParagraph> {
    ast.paragraphs
        .iter()
        .map(|p| {
            let l = &p.locator;
            SourceParagraph {
                index: l.paragraph_index,
                path: l.clause_path.clone(),
                text: ast.active_text[l.byte_start as usize..l.byte_end as usize].to_owned(),
            }
        })
        .collect()
}
pub fn proposed_edit(rows: &[SourceParagraph], p: &ClauseEditProposal) -> PendingEdit {
    let mut found = rows.iter().filter(|r| r.text.contains(&p.quote_excerpt));
    let hit = found.next().filter(|r| {
        !p.quote_excerpt.trim().is_empty()
            && r.text.find(&p.quote_excerpt) == r.text.rfind(&p.quote_excerpt)
            && found.next().is_none()
    });
    PendingEdit {
        paragraph_index: hit.map_or(-1, |r| r.index as i32),
        clause_path: hit.map_or(String::new(), |r| r.path.clone()),
        kind: p.operation,
        expected: p.quote_excerpt.clone(),
        replacement: if matches!(
            p.operation,
            lw_kernel::EditKind::DeleteText | lw_kernel::EditKind::AddCommentOnly
        ) {
            String::new()
        } else {
            p.suggested_text.clone()
        },
        comment: p.rationale.clone(),
        author: String::new(),
        utc: String::new(),
    }
}
fn line(path: String, old: Option<u32>, new: Option<u32>, a: &str, b: &str) -> DiffLine {
    let kind = if old.is_none() {
        "Added"
    } else if new.is_none() {
        "Deleted"
    } else if a == b {
        "Unchanged"
    } else {
        "Modified"
    };
    let start = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let end = a[start..]
        .chars()
        .rev()
        .zip(b[start..].chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    DiffLine {
        kind: kind.into(),
        path,
        old,
        new,
        prefix: a[..start].into(),
        before: a[start..a.len() - end].into(),
        after: b[start..b.len() - end].into(),
        suffix: a[a.len() - end..].into(),
    }
}
fn markup(ast: &LegalDocumentAst) -> BTreeMap<(String, String, u32), usize> {
    let mut m = BTreeMap::new();
    for (label, items) in [("插入修订", &ast.insertions), ("删除修订", &ast.deletions)] {
        for r in items {
            *m.entry((
                label.into(),
                format!("{} {} @{} · {}", r.author, r.time, r.offset, r.fragment),
                r.paragraph_index,
            ))
            .or_default() += 1;
        }
    }
    for c in &ast.comments {
        *m.entry((
            "批注".into(),
            format!("{} · {} · {}", c.id, c.author, c.body),
            c.anchor.paragraph_index,
        ))
        .or_default() += 1;
    }
    m
}
/// Bounded lookahead preserves order without allocating a quadratic matrix.
/// Prefer identical paragraphs, then normalized clause numbers. Moved text is shown twice.
pub fn diff_legal_documents(old: &LegalDocumentAst, new: &LegalDocumentAst) -> Vec<DiffLine> {
    let a = paragraphs(old);
    let b = paragraphs(new);
    let keys = |p: &[SourceParagraph]| {
        p.iter()
            .map(|r| {
                (
                    sha256(r.text.trim().as_bytes()),
                    r.path.split_whitespace().collect::<String>(),
                )
            })
            .collect::<Vec<_>>()
    };
    let x = keys(&a);
    let y = keys(&b);
    let (mut i, mut j) = (0, 0);
    let mut out = vec![];
    while i < a.len() || j < b.len() {
        let left = a.get(i);
        let right = b.get(j);
        let (take_a, take_b) = if let (Some(l), Some(r)) = (left, right) {
            if l.text == r.text {
                (true, true)
            } else {
                let ahead = |v: &[([u8; 32], String)], key: &([u8; 32], String)| {
                    v.iter()
                        .take(64)
                        .position(|k| k.0 == key.0)
                        .unwrap_or(usize::MAX)
                };
                let del = ahead(&x[i + 1..], &y[j]);
                let add = ahead(&y[j + 1..], &x[i]);
                if del < add {
                    (true, false)
                } else if add < del {
                    (false, true)
                } else if x[i].1 != y[j].1 && !x[i].1.is_empty() && !y[j].1.is_empty() {
                    let insert = y[j + 1..].iter().take(64).any(|p| p.1 == x[i].1);
                    (!insert, insert)
                } else {
                    (true, true)
                }
            }
        } else {
            (left.is_some(), right.is_some())
        };
        let l = left.filter(|_| take_a);
        let r = right.filter(|_| take_b);
        out.push(line(
            r.or(l).unwrap().path.clone(),
            l.map(|p| p.index),
            r.map(|p| p.index),
            l.map_or("", |p| &p.text),
            r.map_or("", |p| &p.text),
        ));
        i += usize::from(take_a);
        j += usize::from(take_b);
    }
    let mut latest = markup(new);
    for ((label, text, index), n) in markup(old) {
        let count = latest
            .entry((label.clone(), text.clone(), index))
            .or_default();
        for _ in *count..n {
            out.push(line(label.clone(), Some(index), None, &text, ""))
        }
        *count = count.saturating_sub(n);
    }
    for ((label, text, index), n) in latest {
        for _ in 0..n {
            out.push(line(label.clone(), None, Some(index), "", &text))
        }
    }
    out
}
