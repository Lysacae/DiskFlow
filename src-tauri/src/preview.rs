use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use base64::Engine;
use image::ImageEncoder;
use windows::core::PCWSTR;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetObjectW,
    ReleaseDC, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, SRCCOPY,
    BI_RGB,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, GetIconInfo, DI_NORMAL};

use crate::scan::PreviewRequest;

pub fn load(request: &PreviewRequest) -> Option<String> {
    match request {
        PreviewRequest::None => None,
        PreviewRequest::Image(path) => {
            shell_thumbnail(path).or_else(|| thumbnail(path)).or_else(|| icon_data_url(path))
        }
        PreviewRequest::Icon(path) => icon_data_url(path),
    }
}

fn shell_thumbnail(path: &Path) -> Option<String> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let bitmap = factory
            .GetImage(SIZE { cx: 320, cy: 320 }, SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY)
            .ok()?;
        let png = hbitmap_png(bitmap);
        let _ = DeleteObject(bitmap.into());
        png
    }
}

fn hbitmap_png(bitmap: HBITMAP) -> Option<String> {
    let mut info = BITMAP::default();
    let written = unsafe {
        GetObjectW(
            bitmap.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut info as *mut BITMAP as *mut _),
        )
    };
    if written == 0 {
        return None;
    }
    let width = info.bmWidth.unsigned_abs();
    let height = info.bmHeight.unsigned_abs();
    if width == 0 || height == 0 || width > 1024 || height > 1024 {
        return None;
    }
    let screen = unsafe { GetDC(None) };
    let dest = unsafe { CreateCompatibleDC(Some(screen)) };
    let source = unsafe { CreateCompatibleDC(Some(screen)) };
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let dib = unsafe { CreateDIBSection(Some(dest), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) };
    let Ok(dib) = dib else {
        unsafe {
            let _ = DeleteDC(dest);
            let _ = DeleteDC(source);
            ReleaseDC(None, screen);
        }
        return None;
    };
    let old_dest = unsafe { SelectObject(dest, dib.into()) };
    let old_source = unsafe { SelectObject(source, bitmap.into()) };
    unsafe {
        let _ = BitBlt(dest, 0, 0, width as i32, height as i32, Some(source), 0, 0, SRCCOPY);
    }
    let byte_len = (width * height * 4) as usize;
    let raw = unsafe { std::slice::from_raw_parts(bits as *const u8, byte_len) };
    let mut rgba = Vec::with_capacity(byte_len);
    for px in raw.chunks_exact(4) {
        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
    }
    unsafe {
        SelectObject(dest, old_dest);
        SelectObject(source, old_source);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dest);
        let _ = DeleteDC(source);
        ReleaseDC(None, screen);
    }
    let mut bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
    encoder
        .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
        .ok()?;
    Some(data_url("image/png", &bytes))
}

fn thumbnail(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() == 0 || meta.len() > 40 * 1024 * 1024 {
        return None;
    }
    let image = image::open(path).ok()?;
    let thumb = image.thumbnail(320, 320);
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 82);
    encoder.encode_image(&thumb).ok()?;
    Some(data_url("image/jpeg", &bytes))
}

fn icon_data_url(path: &Path) -> Option<String> {
    let rgba = associated_icon(path)?;
    let (pixels, width, height) = rgba;
    let mut bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
    encoder
        .write_image(
            &pixels,
            width,
            height,
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(data_url("image/png", &bytes))
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn associated_icon(path: &Path) -> Option<(Vec<u8>, u32, u32)> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut info = SHFILEINFOW::default();
    let found = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON,
        )
    };
    if found == 0 || info.hIcon.is_invalid() {
        return None;
    }
    let pixels = hicon_to_rgba(info.hIcon);
    unsafe {
        let _ = DestroyIcon(info.hIcon);
    }
    pixels
}

fn hicon_to_rgba(icon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<(Vec<u8>, u32, u32)> {
    let mut info = windows::Win32::UI::WindowsAndMessaging::ICONINFO::default();
    if unsafe { GetIconInfo(icon, &mut info) }.is_err() {
        return None;
    }
    let mut bmp = BITMAP::default();
    let written = unsafe {
        GetObjectW(
            info.hbmColor.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bmp as *mut BITMAP as *mut _),
        )
    };
    if written == 0 {
        unsafe {
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
        }
        return None;
    }
    let width = bmp.bmWidth.unsigned_abs();
    let height = bmp.bmHeight.unsigned_abs();
    if width == 0 || height == 0 || width > 256 || height > 256 {
        unsafe {
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
        }
        return None;
    }

    let screen = unsafe { GetDC(None) };
    let hdc = unsafe { CreateCompatibleDC(Some(screen)) };
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let dib = unsafe {
        CreateDIBSection(
            Some(hdc),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )
    };
    let Ok(dib) = dib else {
        unsafe {
            let _ = DeleteDC(hdc);
            ReleaseDC(None, screen);
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
        }
        return None;
    };
    let old = unsafe { SelectObject(hdc, dib.into()) };
    unsafe {
        let _ = DrawIconEx(hdc, 0, 0, icon, width as i32, height as i32, 0, None, DI_NORMAL);
    }
    let byte_len = (width * height * 4) as usize;
    let raw = unsafe { std::slice::from_raw_parts(bits as *const u8, byte_len) };
    let mut rgba = Vec::with_capacity(byte_len);
    for px in raw.chunks_exact(4) {
        rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    if rgba.chunks(4).all(|px| px[3] == 0) {
        for px in rgba.chunks_mut(4) {
            px[3] = 255;
        }
    }
    unsafe {
        SelectObject(hdc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(hdc);
        ReleaseDC(None, screen);
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
    }
    Some((rgba, width, height))
}
