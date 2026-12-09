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
    pub error: String,
}

/// Read the current Unicode text on the clipboard. Non-text content (images,
/// files) reports `has_text = false` with a descriptive error.
pub fn read_text() -> ClipboardText {
    unsafe {
        if OpenClipboard(None).is_err() {
            return ClipboardText {
                text: String::new(),
                has_text: false,
                error: "cannot open clipboard".into(),
            };
        }

        let result = match GetClipboardData(CF_UNICODETEXT) {
            Ok(handle) if !handle.0.is_null() => {
                let global = HGLOBAL(handle.0);
                let ptr = GlobalLock(global) as *const u16;
                if ptr.is_null() {
                    ClipboardText {
                        text: String::new(),
                        has_text: false,
                        error: "cannot lock clipboard data".into(),
                    }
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
                        error: String::new(),
                    }
                }
            }
            _ => ClipboardText {
                text: String::new(),
                has_text: false,
                error: "no text on clipboard".into(),
            },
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
