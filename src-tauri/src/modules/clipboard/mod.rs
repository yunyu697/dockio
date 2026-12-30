// Clipboard access: read and write Unicode text on the system clipboard.
// Read is best-effort; write replaces only the text clipboard content. This
// module does not install a background clipboard listener — session history
// is kept on the UI side.

use serde::Serialize;
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

/// CF_UNICODETEXT clipboard format. Defined locally as a u32 because the
/// windows-rs constant lives under the Ole module and wraps a u16 newtype.
const CF_UNICODETEXT: u32 = 13;

#[derive(Debug, Clone, Serialize)]
pub struct ClipboardText {
    pub text: String,
    pub has_text: bool,
    /// 失败时给界面翻译的码：`no_text` / `cannot_open` / `cannot_lock`；
    /// 读到了就是空串。界面按码查双语词条，不再把英文原文端给用户。
    pub code: String,
}

fn failed(code: &str) -> ClipboardText {
    ClipboardText {
        text: String::new(),
        has_text: false,
        code: code.into(),
    }
}

/// Read the current Unicode text on the clipboard. Non-text content (images,
/// files) reports `has_text = false` with code `no_text`.
pub fn read_text() -> ClipboardText {
    unsafe {
        if OpenClipboard(None).is_err() {
            return failed("cannot_open");
        }

        let result = match GetClipboardData(CF_UNICODETEXT) {
            Ok(handle) if !handle.0.is_null() => {
                let global = HGLOBAL(handle.0);
                let ptr = GlobalLock(global) as *const u16;
                if ptr.is_null() {
                    failed("cannot_lock")
                } else {
                    let mut len = 0;
                    while !ptr.add(len).is_null() && *ptr.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(ptr, len);
                    let text = String::from_utf16_lossy(slice);
                    let _ = GlobalUnlock(global);
                    ClipboardText {
                        text,
                        has_text: true,
                        code: String::new(),
                    }
                }
            }
            _ => failed("no_text"),
        };

        let _ = CloseClipboard();
        result
    }
}

/// Replace the clipboard Unicode text. Ownership of the allocated memory
/// transfers to the clipboard; it is not freed here.
pub fn write_text(text: &str) -> Result<(), String> {
    unsafe {
        if OpenClipboard(None).is_err() {
            return Err("cannot open clipboard".into());
        }

        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * 2;

        let global = match GlobalAlloc(GMEM_MOVEABLE, bytes) {
            Ok(g) => g,
            Err(_) => {
                let _ = CloseClipboard();
                return Err("failed to allocate clipboard memory".into());
            }
        };

        let ptr = GlobalLock(global) as *mut u16;
        if ptr.is_null() {
            let _ = CloseClipboard();
            return Err("cannot lock clipboard memory".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(global);

        let _ = EmptyClipboard();
        let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(global.0)));

        let _ = CloseClipboard();
        Ok(())
    }
}
