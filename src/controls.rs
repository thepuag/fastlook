use std::cell::RefCell;
use windows::Win32::{
    Foundation::{COLORREF, HWND, RECT},
    Graphics::Gdi::*,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::GetClientRect},
};

#[derive(Clone, Copy, Debug)]
pub enum Model {
    Media { playing: bool, position: f32, volume: f32 },
    Image,
    Pages { page: u32, total: u32 },
    Generic,
}

#[derive(Clone, Copy, Debug)]
pub enum Action {
    TogglePlay,
    Seek(f32),
    SetVolume(f32),
    ZoomIn,
    ZoomOut,
    PreviousPage,
    NextPage,
    Fullscreen,
}

pub fn bar_height(hwnd: HWND) -> i32 {
    unsafe { (GetDpiForWindow(hwnd).max(96) as i32 * 48 / 96).max(44) }
}

// Mantiene unas pocas fuentes reutilizables para evitar crear y destruir objetos GDI
// en cada repintado. Solo se cachean tamaños de fuente, no contenido de las vistas.
struct FontCache(Vec<(i32, HFONT)>);

impl FontCache {
    unsafe fn get(&mut self, height: i32) -> HFONT {
        if let Some((_, font)) = self.0.iter().find(|(size, _)| *size == height) {
            return *font;
        }
        let mut lf = LOGFONTW { lfHeight: -height, ..Default::default() };
        for (dst, src) in lf.lfFaceName.iter_mut().zip("Segoe UI Symbol".encode_utf16()) {
            *dst = src;
        }
        let font = CreateFontIndirectW(&lf);
        self.0.push((height, font));
        font
    }
}

impl Drop for FontCache {
    fn drop(&mut self) {
        unsafe {
            for (_, font) in self.0.drain(..) { let _ = DeleteObject(font); }
        }
    }
}

thread_local! {
    static FONTS: RefCell<FontCache> = RefCell::new(FontCache(Vec::with_capacity(4)));
}

fn cached_font(height: i32) -> HFONT {
    FONTS.with(|fonts| unsafe { fonts.borrow_mut().get(height) })
}

pub unsafe fn invalidate_bar(hwnd: HWND, erase: bool) {
    let mut client = RECT::default();
    if GetClientRect(hwnd, &mut client).is_err() { return; }
    let top = (client.bottom - bar_height(hwnd)).max(client.top);
    let area = RECT { left: client.left, top, right: client.right, bottom: client.bottom };
    let _ = InvalidateRect(hwnd, Some(&area), erase);
}

fn color(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT { left, top, right, bottom }
}

unsafe fn fill(dc: HDC, r: RECT, c: COLORREF) {
    let brush = CreateSolidBrush(c);
    let _ = FillRect(dc, &r, brush);
    let _ = DeleteObject(brush);
}

unsafe fn text(dc: HDC, r: RECT, value: &str, c: COLORREF, height: i32) {
    let font = cached_font(height);
    let old = SelectObject(dc, font);
    SetTextColor(dc, c);
    SetBkMode(dc, TRANSPARENT);
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    let mut bounds = r;
    let _ = DrawTextW(dc, &mut wide, &mut bounds,
        DRAW_TEXT_FORMAT(0x0001 | 0x0004 | 0x0020 | 0x0800)); // center | vcenter | single line
    let _ = SelectObject(dc, old);
}

fn media_geometry(w: i32, top: i32, bh: i32) -> (RECT, RECT, RECT, RECT) {
    let (seek_right, volume_left, volume_right) = if w < 400 {
        // En ventanas estrechas, compacta ambos deslizadores para que no se
        // solapen con el botón de pantalla completa.
        ((w - 120).max(110), w - 96, w - 74)
    } else {
        (w - 190, w - 170, w - 82)
    };
    (
        rect(12, top + 7, 48, top + bh - 7),
        rect(66, top + bh / 2 - 2, seek_right.max(67), top + bh / 2 + 2),
        rect(volume_left, top + bh / 2 - 2, volume_right, top + bh / 2 + 2),
        rect(w - 56, top + 7, w - 12, top + bh - 7),
    )
}

fn fullscreen_rect(w: i32, top: i32, bh: i32) -> RECT {
    rect(w - 56, top + 7, w - 12, top + bh - 7)
}

pub fn action_at(x: i32, y: i32, w: i32, h: i32, bh: i32, model: Model) -> Option<Action> {
    let top = h - bh;
    if y < top || y >= h { return None; }
    match model {
        Model::Media { .. } => {
            let (play, seek, volume, full) = media_geometry(w, top, bh);
            if x >= play.left && x < play.right { Some(Action::TogglePlay) }
            else if x >= seek.left - 4 && x <= seek.right + 4 {
                Some(Action::Seek(((x - seek.left) as f32 / (seek.right - seek.left).max(1) as f32).clamp(0.0, 1.0)))
            } else if x >= volume.left - 5 && x <= volume.right + 5 {
                Some(Action::SetVolume(((x - volume.left) as f32 / (volume.right - volume.left).max(1) as f32).clamp(0.0, 1.0)))
            } else if x >= full.left && x < full.right { Some(Action::Fullscreen) }
            else { None }
        }
        Model::Image => {
            if (12..48).contains(&x) { Some(Action::ZoomOut) }
            else if (54..90).contains(&x) { Some(Action::ZoomIn) }
            else {
                let r = fullscreen_rect(w, top, bh);
                if x >= r.left && x < r.right { Some(Action::Fullscreen) } else { None }
            }
        }
        Model::Pages { .. } => {
            if (12..46).contains(&x) { Some(Action::PreviousPage) }
            else if (132..166).contains(&x) { Some(Action::NextPage) }
            else {
                let r = fullscreen_rect(w, top, bh);
                if x >= r.left && x < r.right { Some(Action::Fullscreen) } else { None }
            }
        }
        Model::Generic => {
            let r = fullscreen_rect(w, top, bh);
            if x >= r.left && x < r.right { Some(Action::Fullscreen) } else { None }
        }
    }
}

pub fn paint(dc: HDC, hwnd: HWND, w: i32, h: i32, model: Model) {
    let bh = bar_height(hwnd);
    let top = h - bh;
    unsafe {
        fill(dc, rect(0, top, w, h), color(24, 25, 28));
        fill(dc, rect(0, top, w, top + 1), color(65, 66, 70));
        fill(dc, rect(0, top, (w / 5).max(48), top + 2), color(255, 137, 52));
        match model {
            Model::Media { playing, position, volume } => {
                let (play, seek, vol, full) = media_geometry(w, top, bh);
                fill(dc, play, color(43, 45, 50));
                text(dc, play, if playing { "Ⅱ" } else { "▶" }, color(245, 245, 247), bh / 2);
                fill(dc, seek, color(69, 71, 76));
                let end = seek.left + ((seek.right - seek.left) as f32 * position.clamp(0.0, 1.0)) as i32;
                fill(dc, rect(seek.left, seek.top, end.max(seek.left), seek.bottom), color(255, 137, 52));
                let vol_text = rect(vol.left - 20, top, vol.left - 4, h);
                text(dc, vol_text, "♪", color(174, 177, 182), bh / 3);
                fill(dc, vol, color(69, 71, 76));
                let vend = vol.left + ((vol.right - vol.left) as f32 * volume.clamp(0.0, 1.0)) as i32;
                fill(dc, rect(vol.left, vol.top, vend.max(vol.left), vol.bottom), color(255, 137, 52));
                fill(dc, full, color(43, 45, 50));
                text(dc, full, "⛶", color(245, 245, 247), bh / 2);
            }
            Model::Image => {
                let out = rect(12, top + 7, 48, top + bh - 7);
                let inside = rect(54, top + 7, 90, top + bh - 7);
                fill(dc, out, color(43, 45, 50));
                fill(dc, inside, color(43, 45, 50));
                text(dc, out, "−", color(245, 245, 247), bh / 2);
                text(dc, inside, "+", color(245, 245, 247), bh / 2);
                let full = fullscreen_rect(w, top, bh);
                fill(dc, full, color(43, 45, 50));
                text(dc, full, "⛶", color(245, 245, 247), bh / 2);
            }
            Model::Pages { page, total } => {
                let prev = rect(12, top + 7, 46, top + bh - 7);
                let next = rect(132, top + 7, 166, top + bh - 7);
                fill(dc, prev, color(43, 45, 50));
                fill(dc, next, color(43, 45, 50));
                text(dc, prev, "‹", if page > 1 { color(245, 245, 247) } else { color(112, 114, 118) }, bh / 2);
                text(dc, rect(48, top, 130, h), &format!("{} / {}", page, total), color(238, 239, 241), bh / 3);
                text(dc, next, "›", if page < total { color(245, 245, 247) } else { color(112, 114, 118) }, bh / 2);
                let full = fullscreen_rect(w, top, bh);
                fill(dc, full, color(43, 45, 50));
                text(dc, full, "⛶", color(245, 245, 247), bh / 2);
            }
            Model::Generic => {
                let full = fullscreen_rect(w, top, bh);
                fill(dc, full, color(43, 45, 50));
                text(dc, full, "⛶", color(245, 245, 247), bh / 2);
            }
        }
    }
}
