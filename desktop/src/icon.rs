//! Tray icon rendered at runtime from the system icon font (Segoe Fluent
//! Icons on Windows 11, Segoe MDL2 Assets on Windows 10). The glyph matches
//! the built-in tray icons, stays sharp at any DPI, and follows the
//! taskbar's light/dark theme.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS, CreateBitmap, CreateCompatibleDC,
    CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FW_NORMAL, GdiFlush, GetTextFaceW, OUT_DEFAULT_PRECIS, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};
use windows::Win32::Foundation::COLORREF;
use windows::core::{PCWSTR, w};

/// Segoe Fluent Icons / MDL2 "Headphone".
pub const HEADPHONE: char = '\u{E7F6}';

/// True when the taskbar uses the light theme (so the glyph should be dark).
pub fn taskbar_is_light() -> bool {
    let mut value = 0u32;
    let mut size = 4u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as _),
            Some(&mut size),
        )
    };
    status.is_ok() && value == 1
}

/// Renders `glyph` into a `size`×`size` icon. `opacity` dims the idle state.
pub fn glyph_icon(glyph: char, size: i32, light_taskbar: bool, opacity: f32) -> Option<HICON> {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let old_bitmap = SelectObject(dc, color.into());

        let font = [w!("Segoe Fluent Icons"), w!("Segoe MDL2 Assets")].into_iter().find_map(|face| {
            let font = CreateFontW(
                -size, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY, DEFAULT_PITCH.0 as u32, face,
            );
            let previous = SelectObject(dc, font.into());
            let mut actual = [0u16; 64];
            let len = GetTextFaceW(dc, Some(&mut actual)) as usize;
            let wanted = face_name(face);
            if String::from_utf16_lossy(&actual[..len.saturating_sub(1).min(actual.len())]) == wanted {
                Some((font, previous))
            } else {
                SelectObject(dc, previous);
                let _ = DeleteObject(font.into());
                None
            }
        });
        let Some((font, previous_font)) = font else {
            SelectObject(dc, old_bitmap);
            let _ = DeleteObject(color.into());
            let _ = DeleteDC(dc);
            return None;
        };

        // Draw white-on-black; the grey level becomes the alpha channel.
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        let mut text: Vec<u16> = glyph.encode_utf16(&mut [0; 2]).to_vec();
        let mut rect = RECT { left: 0, top: 0, right: size, bottom: size };
        DrawTextW(dc, &mut text, &mut rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        let _ = GdiFlush();

        let rgb: u8 = if light_taskbar { 0x1A } else { 0xFF };
        let pixels = std::slice::from_raw_parts_mut(bits as *mut [u8; 4], (size * size) as usize);
        for px in pixels.iter_mut() {
            let coverage = px[0].max(px[1]).max(px[2]) as f32 / 255.0;
            let alpha = (coverage * opacity * 255.0).round() as u8;
            let premultiplied = ((rgb as u16 * alpha as u16) / 255) as u8;
            *px = [premultiplied, premultiplied, premultiplied, alpha];
        }

        let mask_bits = vec![0u8; ((size + 15) / 16 * 2 * size) as usize];
        let mask = CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr() as _));
        let icon = CreateIconIndirect(&ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color }).ok();

        SelectObject(dc, previous_font);
        SelectObject(dc, old_bitmap);
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        let _ = DeleteDC(dc);
        icon
    }
}

fn face_name(face: PCWSTR) -> String {
    unsafe { face.to_string().unwrap_or_default() }
}
