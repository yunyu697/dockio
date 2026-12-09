// Shell resolution for This PC namespace entries: Explorer-consistent display
// names and icons, pulled through the Shell API instead of registry guesses.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use windows::core::PCWSTR;
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CreateCompatibleDC, CreateDIBSection, DeleteDC,
    DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject, DIB_RGB_COLORS,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    SHGetFileInfoW, SHParseDisplayName, SHFILEINFOW, SHGFI_DISPLAYNAME, SHGFI_ICON,
    SHGFI_PIDL, SHGFI_SMALLICON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DI_NORMAL, DrawIconEx, GetIconInfo, HICON, ICONINFO,
};

const ICON_SIZE: i32 = 32;

/// Ensure COM is initialized on this (possibly pooled) thread; matched with
/// `CoUninitialize` when the guard drops. The Shell APIs need an initialized
/// apartment, otherwise `SHGetFileInfoW` fails to resolve namespace items.
struct ComGuard;

impl ComGuard {
    fn init() -> Self {
        // S_FALSE / RPC_E_CHANGED_MODE are both acceptable: the apartment is
        // already initialized, possibly in another mode.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        Self
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

/// Resolve `::{CLSID}` to a desktop-folder PIDL the Shell APIs understand.
/// The returned pointer must be freed with `CoTaskMemFree`.
fn parse_pidl(clsid: &str) -> Option<*mut ITEMIDLIST> {
    let path = format!("::{clsid}");
    let w = wide(&path);
    let mut pidl: *mut ITEMIDLIST = core::ptr::null_mut();
    unsafe {
        SHParseDisplayName(PCWSTR::from_raw(w.as_ptr()), None, &mut pidl, 0, None)
            .ok()?;
    }
    (!pidl.is_null()).then_some(pidl)
}

/// Resolved Shell label and icon for one namespace CLSID.
#[derive(Debug, Clone, Default)]
pub struct Resolved {
    /// Explorer display label; None when unresolved.
    pub name: Option<String>,
    /// PNG data URL; empty when icon extraction failed.
    pub icon: String,
}

/// Resolve display name and icon in a single Shell call.
pub fn resolve(clsid: &str) -> Resolved {
    let _guard = ComGuard::init();
    let Some(pidl) = parse_pidl(clsid) else {
        return Resolved::default();
    };
    let mut info = SHFILEINFOW::default();
    let ok = unsafe {
        SHGetFileInfoW(
            PCWSTR::from_raw(pidl as *const u16),
            Default::default(),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_DISPLAYNAME | SHGFI_ICON | SHGFI_SMALLICON,
        )
    };
    let hicon = info.hIcon;
    let name = if ok != 0 {
        let n = String::from_utf16_lossy(&info.szDisplayName)
            .trim_matches('\0')
            .trim()
            .to_string();
        (!n.is_empty()).then_some(n)
    } else {
        None
    };

    let icon = if ok != 0 && !hicon.is_invalid() {
        unsafe { render_icon_png(hicon) }.unwrap_or_default()
    } else {
        if !hicon.is_invalid() {
            let _ = unsafe { DestroyIcon(hicon) };
        }
        String::new()
    };
    unsafe { CoTaskMemFree(Some(pidl as *const core::ffi::c_void)) };
    Resolved { name, icon }
}

unsafe fn render_icon_png(hicon: HICON) -> Option<String> {
    let mut icon_info = ICONINFO::default();
    GetIconInfo(hicon, &mut icon_info).ok()?;

    let hdc_screen = GetDC(None);
    let hdc = CreateCompatibleDC(Some(hdc_screen));

    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: ICON_SIZE,
        biHeight: -ICON_SIZE, // top-down rows
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };

    let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
    let hbm = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
    let old = SelectObject(hdc, hbm.into());

    // Draw the icon together with its transparency mask.
    let _ = DrawIconEx(
        hdc,
        0,
        0,
        hicon,
        ICON_SIZE,
        ICON_SIZE,
        0,
        None,
        DI_NORMAL,
    );

    let row_bytes = ICON_SIZE as usize * 4;
    let mut buf = vec![0u8; row_bytes * ICON_SIZE as usize];
    GetDIBits(
        hdc,
        hbm,
        0,
        ICON_SIZE as u32,
        Some(buf.as_mut_ptr() as *mut _),
        &mut bmi,
        DIB_RGB_COLORS,
    );

    let _ = SelectObject(hdc, old);
    let _ = DeleteObject(hbm.into());
    let _ = DeleteDC(hdc);
    let _ = ReleaseDC(None, hdc_screen);

    // Release the color/mask bitmaps owned by the source icon.
    if !icon_info.hbmMask.is_invalid() {
        let _ = DeleteObject(icon_info.hbmMask.into());
    }
    if !icon_info.hbmColor.is_invalid() {
        let _ = DeleteObject(icon_info.hbmColor.into());
    }
    let _ = DestroyIcon(hicon);

    // DIB pixels are BGRA; PNG expects RGBA.
    let mut rgba = Vec::with_capacity(buf.len());
    for px in buf.chunks_exact(4) {
        rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }

    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, ICON_SIZE as u32, ICON_SIZE as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
    }

    let b64 = STANDARD.encode(&png_bytes);
    Some(format!("data:image/png;base64,{b64}"))
}
