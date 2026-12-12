//! Connection-local FTS5 tokenizer. Keep all FFI, including unwinding barriers, here.
use libsqlite3_sys as ffi;
use sqlx::SqliteConnection;
use std::{
    ffi::{c_char, c_int, c_void},
    ptr,
};

pub const VERSION: &str = "lw_zh_v1";
pub const DICTIONARY: &str = "责任上限 授权链 违纪解除 著作权 违约金 验收 不可抗力 表见代理 竞业限制 合作协议 知识产权 个人信息 连带责任 违约责任 付款期限 劳动合同 合同解除 重大过失 保密义务 违约行为 法定代表人 合同审查 送达证据 先履行抗辩权";
pub fn dictionary_digest() -> String {
    hex::encode(lw_kernel::sha256(DICTIONARY.as_bytes()))
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub term: String,
    pub start: usize,
    pub end: usize,
    pub colocated: bool,
}
fn han(c: char) -> bool {
    matches!(c,'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{20000}'..='\u{323af}')
}
fn clause(s: &str) -> Option<usize> {
    let rest = s.strip_prefix('第')?;
    let len = rest
        .chars()
        .take(32)
        .take_while(|c| c.is_ascii_digit() || "一二三四五六七八九十百千零〇两.".contains(*c))
        .map(char::len_utf8)
        .sum::<usize>();
    (len > 0 && rest[len..].starts_with('条')).then_some(len + 6)
}
static WORDS: std::sync::LazyLock<Vec<&str>> =
    std::sync::LazyLock::new(|| DICTIONARY.split_ascii_whitespace().collect());
pub fn tokenize(s: &str, query: bool) -> Vec<Token> {
    let mut result = Vec::new();
    let mut start = 0;
    while start < s.len() {
        let rest = &s[start..];
        let ch = rest.chars().next().unwrap();
        let unit = ch.len_utf8();
        let mut lengths = vec![];
        let mut step = unit;
        if ch.is_ascii_alphanumeric() {
            step = rest
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            if ch.is_ascii_digit() {
                while rest[step..].starts_with('.')
                    && rest
                        .as_bytes()
                        .get(step + 1)
                        .is_some_and(u8::is_ascii_digit)
                {
                    step += 1 + rest[step + 1..]
                        .bytes()
                        .take_while(u8::is_ascii_digit)
                        .count();
                }
            }
            lengths.push(step)
        } else if han(ch) {
            if let Some(n) = clause(rest).or_else(|| {
                WORDS
                    .iter()
                    .copied()
                    .filter(|w| rest.starts_with(w))
                    .map(str::len)
                    .max()
            }) {
                lengths.push(n)
            }
            if let Some(next) = rest[unit..].chars().next().filter(|c| han(*c)) {
                lengths.push(unit + next.len_utf8())
            }
            lengths.push(unit);
            lengths.dedup();
            // Each Han starting position has one primary and co-located alternatives. Query
            // positions advance one Han too, so a phrase can start inside a dictionary word.
            if query {
                lengths.truncate(1)
            }
        }
        for (i, n) in lengths.into_iter().enumerate() {
            result.push(Token {
                term: rest[..n].to_ascii_lowercase(),
                start,
                end: start + n,
                colocated: i > 0,
            })
        }
        start += step;
    }
    result
}
type Emit = unsafe extern "C" fn(*mut c_void, c_int, *const c_char, c_int, c_int, c_int) -> c_int;
unsafe extern "C" fn create(
    _: *mut c_void,
    _: *mut *const c_char,
    n: c_int,
    out: *mut *mut ffi::Fts5Tokenizer,
) -> c_int {
    if out.is_null() || n != 0 {
        return ffi::SQLITE_ERROR;
    }
    // SQLite owns this allocation until xDelete. No state or Rust references cross calls.
    unsafe { *out = Box::into_raw(Box::new(0u8)).cast() };
    ffi::SQLITE_OK
}
unsafe extern "C" fn destroy(p: *mut ffi::Fts5Tokenizer) {
    if !p.is_null() {
        unsafe { drop(Box::from_raw(p.cast::<u8>())) }
    }
}
unsafe extern "C" fn split(
    _: *mut ffi::Fts5Tokenizer,
    ctx: *mut c_void,
    flags: c_int,
    raw: *const c_char,
    n: c_int,
    emit: Option<Emit>,
) -> c_int {
    std::panic::catch_unwind(|| {
        if n == 0 {
            return ffi::SQLITE_OK;
        }
        let Some(emit) = emit else {
            return ffi::SQLITE_ERROR;
        };
        if raw.is_null() || !(0..=65536).contains(&n) {
            return ffi::SQLITE_TOOBIG;
        }
        // SQLite supplies exactly n bytes valid for this callback. Token memory remains
        // alive until the synchronous xToken returns. All offsets are byte positions.
        let Ok(s) =
            std::str::from_utf8(unsafe { std::slice::from_raw_parts(raw.cast(), n as usize) })
        else {
            return ffi::SQLITE_ERROR;
        };
        for t in tokenize(s, flags & ffi::FTS5_TOKENIZE_QUERY != 0) {
            let rc = unsafe {
                emit(
                    ctx,
                    if t.colocated {
                        ffi::FTS5_TOKEN_COLOCATED
                    } else {
                        0
                    },
                    t.term.as_ptr().cast(),
                    t.term.len() as i32,
                    t.start as i32,
                    t.end as i32,
                )
            };
            if rc != ffi::SQLITE_OK {
                return rc;
            }
        }
        ffi::SQLITE_OK
    })
    .unwrap_or(ffi::SQLITE_ERROR)
}
pub(crate) async fn register(conn: &mut SqliteConnection) -> Result<(), sqlx::Error> {
    let mut handle = conn.lock_handle().await?;
    let db = handle.as_raw_handle().as_ptr();
    let mut api: *mut ffi::fts5_api = ptr::null_mut();
    let mut stmt = ptr::null_mut();
    let err = || sqlx::Error::Protocol("lw_zh_v1 registration failed".into());
    // The locked SQLx handle excludes concurrent SQLite access. SQLite writes the
    // API pointer only during step. Finalize before returning or using the API.
    unsafe {
        // SQLite owns argv and its byte buffer for the duration of this scalar call.
        unsafe extern "C" fn digest(
            ctx: *mut ffi::sqlite3_context,
            _: i32,
            argv: *mut *mut ffi::sqlite3_value,
        ) {
            unsafe {
                let p = ffi::sqlite3_value_blob(*argv);
                let n = ffi::sqlite3_value_bytes(*argv);
                if p.is_null() {
                    return;
                }
                let hash = lw_kernel::sha256(std::slice::from_raw_parts(p.cast(), n as usize));
                ffi::sqlite3_result_blob(ctx, hash.as_ptr().cast(), 32, ffi::SQLITE_TRANSIENT());
            }
        }
        if ffi::sqlite3_create_function_v2(
            db,
            c"lw_sha256".as_ptr(),
            1,
            ffi::SQLITE_UTF8 | ffi::SQLITE_DETERMINISTIC | ffi::SQLITE_INNOCUOUS,
            ptr::null_mut(),
            Some(digest),
            None,
            None,
            None,
        ) != ffi::SQLITE_OK
        {
            return Err(err());
        }
        if ffi::sqlite3_prepare_v2(
            db,
            c"SELECT fts5(?1)".as_ptr(),
            -1,
            &mut stmt,
            ptr::null_mut(),
        ) != ffi::SQLITE_OK
        {
            return Err(err());
        }
        let bound = ffi::sqlite3_bind_pointer(
            stmt,
            1,
            (&raw mut api).cast(),
            c"fts5_api_ptr".as_ptr(),
            None,
        );
        let ok = bound == ffi::SQLITE_OK && ffi::sqlite3_step(stmt) == ffi::SQLITE_ROW;
        let end = ffi::sqlite3_finalize(stmt);
        if !ok || end != ffi::SQLITE_OK || api.is_null() {
            return Err(err());
        }
        let mut vtable = ffi::fts5_tokenizer {
            xCreate: Some(create),
            xDelete: Some(destroy),
            xTokenize: Some(split),
        };
        let register = (*api).xCreateTokenizer.ok_or_else(err)?;
        if register(
            api,
            c"lw_zh_v1".as_ptr(),
            ptr::null_mut(),
            &mut vtable,
            None,
        ) != ffi::SQLITE_OK
        {
            return Err(err());
        }
    }
    Ok(())
}
