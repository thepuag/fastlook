use super::{bar::{Action, Item}, fail, View};
use resvg::tiny_skia::Pixmap;
use std::path::{Path, PathBuf};
use windows::core::{Result, HSTRING};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::Shell::*, UI::WindowsAndMessaging::*};

pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "ico", "heic", "avif"];

pub struct Image {
    bmp: HBITMAP, w: i32, h: i32, pub area: RECT,
    zoom: f32, offset: (i32, i32), last: Option<(i32, i32)>,
    hires: Option<(PathBuf, (i32, i32))>, // se recarga con más detalle al ampliar
}

fn dimensions(bmp: HBITMAP) -> (i32, i32) {
    let mut i = BITMAP::default();
    unsafe { GetObjectW(bmp, std::mem::size_of::<BITMAP>() as i32, Some(&mut i as *mut _ as _)); }
    (i.bmWidth, i.bmHeight)
}

fn shell(path: &Path, max: (i32, i32)) -> Result<HBITMAP> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
        factory.GetImage(SIZE { cx: max.0, cy: max.1 }, SIIGBF_RESIZETOFIT)
    }
}

impl Image {
    fn new(bmp: HBITMAP) -> Image {
        let (w, h) = dimensions(bmp);
        Image { bmp, w, h, area: RECT::default(), zoom: 1.0, offset: (0, 0), last: None, hires: None }
    }

    fn zoom_by(&mut self, f: f32) {
        self.set_zoom(self.zoom * f);
        if self.zoom <= 1.0 { self.offset = (0, 0); return; }
        if let Some((path, max)) = self.hires.take() {
            if let Ok(bmp) = shell(&path, (max.0 * 3, max.1 * 3)) {
                unsafe { let _ = DeleteObject(self.bmp); }
                (self.w, self.h) = dimensions(bmp);
                self.bmp = bmp;
            }
        }
    }

    pub(super) fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(0.25, 8.0);
        if self.zoom <= 1.0 { self.offset = (0, 0); }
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
    fn size(&self) -> (i32, i32) { (self.w, self.h) }
    fn layout(&mut self, r: RECT) { self.area = r; }
    fn paint(&self, dc: HDC) {
        let a = self.area;
        let (aw, ah) = (a.right - a.left, a.bottom - a.top);
        let fit = (aw as f32 / self.w.max(1) as f32).min(ah as f32 / self.h.max(1) as f32).min(1.0);
        let (w, h) = ((self.w as f32 * fit * self.zoom) as i32, (self.h as f32 * fit * self.zoom) as i32);
        unsafe {
            let mem = CreateCompatibleDC(dc);
            let old = SelectObject(mem, self.bmp);
            let saved = SaveDC(dc);
            IntersectClipRect(dc, a.left, a.top, a.right, a.bottom);
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None);
            let _ = StretchBlt(dc, a.left + (aw - w) / 2 + self.offset.0, a.top + (ah - h) / 2 + self.offset.1,
                w, h, mem, 0, 0, self.w, self.h, SRCCOPY);
            let _ = RestoreDC(dc, saved);
            SelectObject(mem, old);
            let _ = DeleteDC(mem);
        }
    }
    fn controls(&self) -> Vec<Item> {
        vec![Item::Button("\u{E71F}", Action::ZoomOut), Item::Button("\u{E8A3}", Action::ZoomIn)]
    }
    fn action(&mut self, a: Action) {
        match a { Action::ZoomIn => self.zoom_by(1.25), Action::ZoomOut => self.zoom_by(0.8), _ => {} }
    }
    fn pans(&self) -> bool { self.zoom > 1.0 }
    fn event(&mut self, msg: u32, w: WPARAM, l: LPARAM) {
        let p = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
        match msg {
            WM_MOUSEWHEEL => self.zoom_by(if ((w.0 >> 16) as i16) > 0 { 1.15 } else { 0.87 }),
            WM_LBUTTONDOWN if self.pans() => self.last = Some(p),
            WM_MOUSEMOVE => if let Some(last) = self.last {
                self.offset = (self.offset.0 + p.0 - last.0, self.offset.1 + p.1 - last.1);
                self.last = Some(p);
            },
            WM_LBUTTONUP => self.last = None,
            _ => {}
        }
    }
}

impl Drop for Image {
    fn drop(&mut self) { unsafe { let _ = DeleteObject(self.bmp); } }
}

pub fn open(_: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
    let mut image = Image::new(shell(path, max)?);
    image.hires = Some((path.to_path_buf(), max));
    Ok(Box::new(image))
}
