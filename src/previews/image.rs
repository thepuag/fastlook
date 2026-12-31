use super::{fail, View};
use crate::controls::{Action, Model};
use resvg::tiny_skia::Pixmap;
use std::path::Path;
use windows::core::{Result, HSTRING};
use windows::Win32::{Foundation::{HWND, SIZE}, Graphics::Gdi::*, UI::Shell::*};

pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "ico", "heic", "avif"];

pub struct Image { bmp: HBITMAP, w: i32, h: i32, client: (i32, i32), zoom: f32 }

impl Image {
    fn new(bmp: HBITMAP) -> Image {
        let mut i = BITMAP::default();
        unsafe { GetObjectW(bmp, std::mem::size_of::<BITMAP>() as i32, Some(&mut i as *mut _ as _)); }
        Image { bmp, w: i.bmWidth, h: i.bmHeight, client: (0, 0), zoom: 1.0 }
    }
}

/// Convierte RGBA (SVG y PDF) en un bitmap de Windows
pub fn from_pixmap(p: &Pixmap) -> Result<Image> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: p.width() as i32, biHeight: -(p.height() as i32),
            biPlanes: 1, biBitCount: 32, ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).map_err(fail)?;
        let out = std::slice::from_raw_parts_mut(bits as *mut u8, p.data().len());
        for (d, s) in out.chunks_exact_mut(4).zip(p.data().chunks_exact(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
        }
        Ok(Image::new(bmp))
    }
}

impl View for Image {
    fn size(&self) -> (i32, i32) { (self.w.max(240), self.h.max(180)) }
    fn layout(&mut self, w: i32, h: i32) { self.client = (w, h); }
    fn paint(&self, dc: HDC) {
        if self.client.0 <= 0 || self.client.1 <= 0 || self.w <= 0 || self.h <= 0 { return; }
        let fit = (self.client.0 as f32 / self.w as f32)
            .min(self.client.1 as f32 / self.h as f32);
        let scale = fit * self.zoom;
        let (dw, dh) = (((self.w as f32 * scale) as i32).max(1), ((self.h as f32 * scale) as i32).max(1));
        unsafe {
            let mem = CreateCompatibleDC(dc);
            let old = SelectObject(mem, self.bmp);
            let previous_mode = SetStretchBltMode(dc, HALFTONE);
            let _ = StretchBlt(dc, (self.client.0 - dw) / 2, (self.client.1 - dh) / 2, dw, dh,
                mem, 0, 0, self.w, self.h, SRCCOPY);
            let _ = SetStretchBltMode(dc, STRETCH_BLT_MODE(previous_mode));
            let _ = SelectObject(mem, old);
            let _ = DeleteDC(mem);
        }
    }

    fn control_model(&self) -> Model { Model::Image }

    fn control_action(&mut self, action: Action) {
        match action {
            Action::ZoomIn => self.zoom = (self.zoom * 1.25).min(5.0),
            Action::ZoomOut => self.zoom = (self.zoom / 1.25).max(0.25),
            _ => {}
        }
    }
}

impl Drop for Image {
    fn drop(&mut self) { unsafe { let _ = DeleteObject(self.bmp); } }
}

pub fn open(_: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
        let bmp = factory.GetImage(SIZE { cx: max.0, cy: max.1 }, SIIGBF_RESIZETOFIT)?;
        Ok(Box::new(Image::new(bmp)))
    }
}
