//! Barra de controles reutilizable: cada vista declara sus elementos
use windows::Win32::{Foundation::*, Graphics::Gdi::*};

#[derive(Clone, Copy)]
pub enum Action { None, PlayPause, Seek(f32), Volume(f32), ZoomIn, ZoomOut, Prev, Next, Full }
pub enum Item { Button(&'static str, Action), Seek(f32), Volume(f32), Label(String) }

pub const BG: COLORREF = COLORREF(0x00141414);
const FG: COLORREF = COLORREF(0x00D0D0D0);
const TRACK: COLORREF = COLORREF(0x00404040);
const ACCENT: COLORREF = COLORREF(0x00008CFF); // naranja (formato BGR)

fn rects(items: &[Item], r: RECT) -> Vec<RECT> {
    let u = r.bottom - r.top;
    let width = |i: &Item| match i { Item::Button(..) => u, Item::Seek(_) => 0, Item::Volume(_) => u * 2, Item::Label(_) => u * 3 };
    let fixed: i32 = items.iter().map(width).sum();
    let seek = items.iter().any(|i| matches!(i, Item::Seek(_)));
    let free = (r.right - r.left - fixed - u / 2).max(0);
    let mut x = r.left + if seek { u / 4 } else { (r.right - r.left - fixed) / 2 };
    items.iter().map(|i| {
        let w = if matches!(i, Item::Seek(_)) { free } else { width(i) };
        let out = RECT { left: x, top: r.top, right: x + w, bottom: r.bottom };
        x += w;
        out
    }).collect()
}

/// Valor de un deslizador según la posición horizontal del ratón
pub fn slide(items: &[Item], r: RECT, x: i32, volume: bool) -> Option<Action> {
    let pad = (r.bottom - r.top) / 5;
    items.iter().zip(rects(items, r)).find_map(|(i, b)| {
        let f = ((x - b.left - pad) as f32 / (b.right - b.left - 2 * pad).max(1) as f32).clamp(0.0, 1.0);
        match i {
            Item::Seek(_) if !volume => Some(Action::Seek(f)),
            Item::Volume(_) if volume => Some(Action::Volume(f)),
            _ => None,
        }
    })
}

pub fn hit(items: &[Item], r: RECT, x: i32, y: i32) -> Option<Action> {
    let (item, _) = items.iter().zip(rects(items, r))
        .find(|(_, b)| x >= b.left && x < b.right && y >= b.top && y < b.bottom)?;
    match item {
        Item::Button(_, Action::None) | Item::Label(_) => None,
        Item::Button(_, a) => Some(*a),
        Item::Seek(_) => slide(items, r, x, false),
        Item::Volume(_) => slide(items, r, x, true),
    }
}

pub unsafe fn font(height: i32, face: &str) -> HFONT {
    let mut lf = LOGFONTW { lfHeight: -height, ..Default::default() };
    for (d, s) in lf.lfFaceName.iter_mut().zip(face.encode_utf16()) { *d = s; }
    CreateFontIndirectW(&lf)
}

pub unsafe fn fill(dc: HDC, r: RECT, color: COLORREF) {
    let brush = CreateSolidBrush(color);
    FillRect(dc, &r, brush);
    let _ = DeleteObject(brush);
}

pub unsafe fn draw(dc: HDC, r: RECT, items: &[Item], hover: POINT) {
    let u = r.bottom - r.top;
    fill(dc, r, BG);
    let (icons, text) = (font(u * 3 / 8, "Segoe MDL2 Assets"), font(u * 3 / 10, "Segoe UI"));
    let original = SelectObject(dc, text);
    SetBkMode(dc, TRANSPARENT);
    for (item, mut b) in items.iter().zip(rects(items, r)) {
        match item {
            Item::Button(label, _) => {
                let over = hover.x >= b.left && hover.x < b.right && hover.y >= b.top && hover.y < b.bottom;
                SelectObject(dc, icons);
                SetTextColor(dc, if over { ACCENT } else { FG });
                let mut t: Vec<u16> = label.encode_utf16().collect();
                DrawTextW(dc, &mut t, &mut b, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            Item::Label(label) => {
                SelectObject(dc, text);
                SetTextColor(dc, FG);
                let mut t: Vec<u16> = label.encode_utf16().collect();
                DrawTextW(dc, &mut t, &mut b, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            }
            Item::Seek(v) | Item::Volume(v) => {
                let (pad, mid, h, k) = (u / 5, (b.top + b.bottom) / 2, (u / 24).max(1), u / 9);
                let mut track = RECT { left: b.left + pad, top: mid - h, right: b.right - pad, bottom: mid + h };
                fill(dc, track, TRACK);
                track.right = track.left + ((track.right - track.left) as f32 * v.clamp(0.0, 1.0)) as i32;
                fill(dc, track, ACCENT);
                let brush = CreateSolidBrush(ACCENT);
                let old_brush = SelectObject(dc, brush);
                let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
                let _ = Ellipse(dc, track.right - k, mid - k, track.right + k, mid + k);
                SelectObject(dc, old_brush);
                SelectObject(dc, old_pen);
                let _ = DeleteObject(brush);
            }
        }
    }
    SelectObject(dc, original);
    let _ = DeleteObject(icons);
    let _ = DeleteObject(text);
}
