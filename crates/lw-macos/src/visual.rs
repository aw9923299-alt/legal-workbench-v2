use super::Native;
use lw_kernel::*;
use std::ffi::{CStr, CString, c_char};
#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn lw_read_document(p: *const u8, n: usize, pdf: bool, index: i32) -> *mut c_char;
    fn lw_release(p: *mut c_char);
    fn lw_authorize(prompt: *const c_char) -> i32;
    fn lw_synthetic(kind: i32, n: *mut usize) -> *mut u8;
}
impl BiometricAuth for Native {
    fn verify(&self, prompt: &str) -> Result<Method, AuthError> {
        let p = CString::new(prompt).map_err(|_| AuthError::AuthFailed)?;
        #[cfg(target_os = "macos")]
        match unsafe { lw_authorize(p.as_ptr()) } {
            1 => Ok(Method::TouchId),
            2 => Ok(Method::DevicePassword),
            3 => Ok(Method::DeviceOwner),
            -1 => Err(AuthError::AuthCancelled),
            _ => Err(AuthError::AuthFailed),
        }
        #[cfg(not(target_os = "macos"))]
        Err(AuthError::AuthFailed)
    }
}
fn read<T: serde::de::DeserializeOwned>(
    data: &[u8],
    pdf: bool,
    index: i32,
) -> Result<T, VisualError> {
    if data.len() > 25 * 1024 * 1024 || index >= 200 {
        return Err(VisualError::Limit);
    }
    if data.is_empty() {
        return Err(VisualError::Invalid);
    }
    #[cfg(target_os = "macos")]
    unsafe {
        // Bound raster memory and concurrent Vision requests process-wide.
        static DOCUMENT: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = DOCUMENT.lock().map_err(|_| VisualError::Invalid)?;
        // NSData copies the slice synchronously. Native results are strdup-owned.
        let p = lw_read_document(data.as_ptr(), data.len(), pdf, index);
        if p.is_null() {
            return Err(VisualError::Invalid);
        }
        let bytes = CStr::from_ptr(p).to_bytes();
        let r = match bytes {
            b"encrypted" => Err(VisualError::Encrypted),
            b"limit" => Err(VisualError::Limit),
            _ => serde_json::from_slice(bytes).map_err(|_| VisualError::Invalid),
        };
        lw_release(p);
        r
    }
    #[cfg(not(target_os = "macos"))]
    Err(VisualError::Invalid)
}
impl PdfOcrBackend for Native {
    fn extract(&self, data: &[u8], pdf: bool) -> Result<Vec<VisualPage>, VisualError> {
        read(data, pdf, -1)
    }
    fn render(&self, data: &[u8], pdf: bool, index: u32) -> Result<String, VisualError> {
        read(data, pdf, index.try_into().map_err(|_| VisualError::Limit)?)
    }
}
#[cfg(target_os = "macos")]
pub fn synthetic_document(kind: i32) -> Vec<u8> {
    let mut n = 0;
    unsafe {
        let p = lw_synthetic(kind, &mut n);
        assert!(!p.is_null());
        let v = std::slice::from_raw_parts(p, n).to_vec();
        lw_release(p.cast());
        v
    }
}
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    #[test]
    fn genuine_chinese_pdf_and_scan() {
        // Exercise the same native process repeatedly, including after a blank page.
        for kind in [0, 1, 1, 2, 1] {
            let data = synthetic_document(kind);
            eprintln!("extract {kind} {}", data.len());
            let p = &Native.extract(&data, kind == 0).unwrap()[0];
            eprintln!("native kind={kind} {p:?}");
            assert_eq!(
                p.extraction_kind,
                if kind == 0 { "pdf_text" } else { "vision_ocr" }
            );
            assert_eq!(p.low_confidence, kind == 2 || p.confidence < 0.65);
            if kind < 2 {
                assert!(
                    p.lines
                        .iter()
                        .any(|l| l.text.replace(' ', "").contains("责任上限"))
                );
                for line in &p.lines {
                    assert!(!line.bboxes.is_empty());
                    for b in &line.bboxes {
                        assert!(
                            b.x >= 0.
                                && b.y >= 0.
                                && b.w > 0.
                                && b.h > 0.
                                && b.x + b.w <= 1.000001
                                && b.y + b.h <= 1.000001
                        )
                    }
                }
            }
            assert!(
                Native
                    .render(&data, kind == 0, 0)
                    .unwrap()
                    .starts_with("iVBOR")
            );
        }
        assert_eq!(
            Native.extract(&synthetic_document(3), true),
            Err(VisualError::Encrypted)
        );
        assert_eq!(Native.extract(&[1, 2, 3], true), Err(VisualError::Invalid));
        assert_eq!(
            Native.extract(&synthetic_document(4), true),
            Err(VisualError::Limit)
        );
        assert_eq!(
            Native.extract(&vec![0; 25 * 1024 * 1024 + 1], true),
            Err(VisualError::Limit)
        );
    }
}
