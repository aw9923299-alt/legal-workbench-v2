//! Offline intake. HTML is never interpreted, rendered, or dereferenced.
use super::{ParseError::*, Result};
use lw_kernel::CaseInfo;
use regex::Regex;
use std::collections::BTreeMap;
pub const MAX_MAIL: usize = 25 * 1024 * 1024;
#[derive(Default)]
struct Message {
    plain: String,
    attachments: Vec<(String, Vec<u8>)>,
    notes: Vec<String>,
    parts: u32,
    count: u32,
}
pub struct Intake {
    pub info: CaseInfo,
    pub date: String,
    pub notes: Vec<String>,
    pub files: Vec<(String, Vec<u8>)>,
}
fn info(channel: &str, title: &str, sender: &str, body: &str) -> CaseInfo {
    CaseInfo {
        title: title.trim().chars().take(60).collect(),
        source_channel: channel.into(),
        requester: sender.trim().chars().take(60).collect(),
        summary: body.trim().chars().take(800).collect(),
        category: String::new(),
        risk_level: String::new(),
        counterparty: String::new(),
    }
}
pub fn wechat(raw: &str) -> Result<Intake> {
    if raw.len() > 48000 {
        return Err(FileLimit);
    }
    if raw.trim().is_empty() || raw.contains('\0') {
        return Err(Invalid);
    }
    let pattern=Regex::new(r"^(?:(.{1,40}?)\s+)?((?:(?:\d{4}[-/.年])?\d{1,2}[-/.月]\d{1,2}日?|昨天|今天|星期[一二三四五六日])?\s*(?:上午|下午)?\d{1,2}:\d{2}(?::\d{2})?)\s*(.*)$").unwrap();
    let (mut sender, mut date, mut text) = (String::new(), String::new(), Vec::new());
    let mut quotes = 0;
    for s in raw.lines().map(str::trim).filter(|x| !x.is_empty()) {
        if s.starts_with(['>', '「', '【']) || s.starts_with("引用") || s.starts_with("——")
        {
            quotes += 1;
            continue;
        }
        if let Some(c) = pattern.captures(s) {
            if sender.is_empty() {
                sender = c
                    .get(1)
                    .map_or("", |m| m.as_str())
                    .trim_end_matches([':', '：'])
                    .into()
            }
            if date.is_empty() {
                date = c[2].trim().into()
            }
            if !c[3].is_empty() {
                text.push(c[3].to_string())
            }
        } else if let Some((name, line)) = s
            .split_once([':', '：'])
            .filter(|(n, _)| n.chars().count() <= 20)
        {
            if sender.is_empty() {
                sender = name.into()
            }
            if !line.trim().is_empty() {
                text.push(line.trim().to_owned())
            }
        } else {
            text.push(s.to_owned())
        }
    }
    Ok(Intake {
        info: info(
            "wechat",
            text.first().map_or("微信交办", String::as_str),
            &sender,
            &text.join("\n"),
        ),
        date,
        notes: vec![format!("引用或分隔行 {quotes} 条，完整原文仅保存在本案。")],
        files: vec![("微信原文.txt".into(), raw.as_bytes().to_vec())],
    })
}
fn charset(bytes: &[u8], name: &str) -> Result<String> {
    match name.to_ascii_lowercase().as_str() {
        "gbk" | "gb2312" | "gb18030" | "cp936" => {
            let table = include_bytes!("gbk.bin");
            let mut it = bytes.iter().copied();
            let mut out = String::new();
            while let Some(c) = it.next() {
                if c < 128 {
                    out.push(c as char);
                    continue;
                }
                if c == 128 {
                    out.push('€');
                    continue;
                }
                let d = it.next().ok_or(Encoding)?;
                if c > 254 || !(64..=254).contains(&d) {
                    return Err(Encoding);
                }
                let i = 2 * ((c - 129) as usize * 191 + (d - 64) as usize);
                let cp = u16::from_le_bytes([table[i], table[i + 1]]);
                if cp == 0 {
                    return Err(Encoding);
                }
                out.push(char::from_u32(cp.into()).ok_or(Encoding)?)
            }
            Ok(out)
        }
        "utf-8" | "us-ascii" | "utf8" | "" => {
            String::from_utf8(bytes.to_vec()).map_err(|_| Encoding)
        }
        _ => Err(Encoding),
    }
}
fn b64(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = vec![];
    let (mut bits, mut buf, mut pads) = (0, 0u16, 0);
    for b in data.iter().copied().filter(|c| !c.is_ascii_whitespace()) {
        if b == b'=' {
            pads += 1;
            if pads > 2 {
                return Err(Encoding);
            }
            continue;
        }
        if pads > 0 {
            return Err(Encoding);
        }
        let v = match b {
            b'A'..=b'Z' => b - 65,
            b'a'..=b'z' => b - 71,
            b'0'..=b'9' => b + 4,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(Encoding),
        };
        buf = (buf << 6) | v as u16;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8)
        }
    }
    if bits == 6 || bits != pads * 2 || buf & ((1 << bits) - 1) != 0 {
        return Err(Encoding);
    }
    Ok(out)
}
fn qp(data: &[u8], word: bool) -> Result<Vec<u8>> {
    let mut out = vec![];
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            b'=' if data[i..].starts_with(b"=\r\n") => i += 2,
            b'=' if data[i..].starts_with(b"=\n") => i += 1,
            b'=' => {
                let s = std::str::from_utf8(data.get(i + 1..i + 3).ok_or(Encoding)?)
                    .map_err(|_| Encoding)?;
                out.push(u8::from_str_radix(s, 16).map_err(|_| Encoding)?);
                i += 2
            }
            b'_' if word => out.push(32),
            c => out.push(c),
        }
        i += 1
    }
    Ok(out)
}
fn words(s: &str) -> Result<String> {
    let re = Regex::new(r"=\?([^? ]{1,24})\?([QqBb])\?([^?]*)\?=").unwrap();
    let mut out = String::new();
    let mut i = 0;
    for c in re.captures_iter(s) {
        let m = c.get(0).unwrap();
        let gap = &s[i..m.start()];
        if i == 0 || !gap.trim().is_empty() {
            out.push_str(gap)
        }
        let bytes = if c[2].eq_ignore_ascii_case("b") {
            b64(c[3].as_bytes())?
        } else {
            qp(c[3].as_bytes(), true)?
        };
        out.push_str(&charset(&bytes, &c[1])?);
        i = m.end()
    }
    out.push_str(&s[i..]);
    Ok(out)
}
type Headers = BTreeMap<String, String>;
fn headers(raw: &[u8]) -> Result<(Headers, &[u8])> {
    let mut fields = Headers::new();
    let mut key = String::new();
    let mut pos = 0;
    for line in raw.split_inclusive(|&c| c == 10) {
        pos += line.len();
        if pos > 65536 || fields.len() > 200 {
            return Err(FileLimit);
        }
        let s = std::str::from_utf8(line)
            .map_err(|_| Encoding)?
            .trim_end_matches(['\r', '\n']);
        if s.is_empty() {
            return Ok((fields, &raw[pos..]));
        }
        if s.starts_with([' ', '\t']) && !key.is_empty() {
            let v = fields.get_mut(&key).ok_or(Invalid)?;
            v.push(' ');
            v.push_str(s.trim())
        } else {
            let (k, v) = s.split_once(':').ok_or(Invalid)?;
            key = k.to_ascii_lowercase();
            fields.entry(key.clone()).or_insert(v.trim().into());
        }
    }
    Err(Invalid)
}
fn param<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    s.split(';')
        .skip(1)
        .filter_map(|s| s.trim().split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim().trim_matches('"'))
}
impl Message {
    fn read(&mut self, h: &Headers, body: &[u8], depth: u8) -> Result<()> {
        self.parts += 1;
        if self.parts > 100 || depth > 8 {
            return Err(FileLimit);
        }
        let ct = h.get("content-type").map_or("text/plain", String::as_str);
        let ty = ct.split(';').next().unwrap().trim().to_ascii_lowercase();
        if ty.starts_with("multipart/") {
            let boundary = param(ct, "boundary")
                .filter(|s| !s.is_empty() && s.len() <= 100)
                .ok_or(Invalid)?;
            let marker = format!("--{boundary}");
            let last = format!("{marker}--");
            let (mut start, mut offset) = (None, 0usize);
            for line in body.split_inclusive(|&b| b == 10) {
                let mark = line.trim_ascii_end();
                if mark == marker.as_bytes() || mark == last.as_bytes() {
                    if let Some(a) = start {
                        let bytes = &body[a..offset];
                        let part = bytes
                            .strip_suffix(b"\r\n")
                            .or_else(|| bytes.strip_suffix(b"\n"))
                            .unwrap_or(bytes);
                        let (head, rest) = headers(part)?;
                        self.read(&head, rest, depth + 1)?
                    }
                    if mark == last.as_bytes() {
                        return Ok(());
                    }
                    start = Some(offset + line.len())
                }
                offset += line.len()
            }
            return Err(Invalid);
        }
        let cd = h.get("content-disposition").map_or("", String::as_str);
        let name = param(cd, "filename").or_else(|| param(ct, "name"));
        let attachment = name.is_some()
            || cd.to_lowercase().starts_with("attachment")
            || param(cd, "filename*").is_some();
        if attachment {
            self.count += 1;
            if self.count > 10 {
                return Err(FileLimit);
            }
        } else if ty != "text/plain" || !self.plain.is_empty() {
            return Ok(());
        }
        let bytes = match h
            .get("content-transfer-encoding")
            .cloned()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "base64" => b64(body)?,
            "quoted-printable" => qp(body, false)?,
            "" | "7bit" | "8bit" | "binary" => body.to_vec(),
            _ => return Err(Encoding),
        };
        if !attachment {
            self.plain = charset(&bytes, param(ct, "charset").unwrap_or("utf-8"))?;
            return Ok(());
        }
        let name = words(name.unwrap_or(""))?;
        if name.len() > 240
            || name.starts_with('.')
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
            || !matches!(
                name.rsplit_once('.')
                    .map(|(_, s)| s.to_ascii_lowercase())
                    .as_deref(),
                Some("docx" | "pdf" | "png" | "jpg" | "md" | "txt")
            )
        {
            self.notes.push("已忽略不支持的附件或不安全的文件名".into());
            return Ok(());
        }
        self.attachments.push((name, bytes));
        Ok(())
    }
}
pub fn eml(data: &[u8]) -> Result<Intake> {
    if data.len() > MAX_MAIL {
        return Err(FileLimit);
    }
    let (head, body) = headers(data)?;
    let mut msg = Message::default();
    msg.read(&head, body, 0)?;
    let title = words(head.get("subject").map_or("邮件交办", String::as_str))?;
    let from = words(head.get("from").map_or("", String::as_str))?;
    let date = head.get("date").cloned().unwrap_or_default();
    if msg.plain.trim().is_empty() {
        msg.notes
            .push("没有可读纯文本，未加载 HTML 或远程内容。".into())
    }
    let mut files = vec![(
        "邮件正文.txt".into(),
        format!("{title}\n{from}\n{date}\n{}", msg.plain).into_bytes(),
    )];
    files.extend(msg.attachments);
    Ok(Intake {
        info: info("email", &title, &from, &msg.plain),
        date,
        notes: msg.notes,
        files,
    })
}
#[test]
fn mime_words_and_limits() {
    let m=eml(b"Subject: =?GBK?B?1tDOxA==?=\r\nFrom: =?UTF-8?Q?Legal_Team?=\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nA=20B").unwrap();
    assert_eq!(
        (
            m.info.title.as_str(),
            m.info.requester.as_str(),
            m.info.summary.as_str()
        ),
        ("中文", "Legal Team", "A B")
    );
    assert!(eml(b"Content-Type: multipart/mixed;boundary=a\n\n--a\n\n").is_err());
    assert_eq!(
        wechat("王明 2026-12-12 08:00\n请看合同\n> 引用")
            .unwrap()
            .info
            .requester,
        "王明"
    )
}
