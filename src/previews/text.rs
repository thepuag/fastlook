use super::{bar::{self, Action, Item}, child, View};
use std::{io::Read, path::Path};
use windows::core::{w, Result, HSTRING};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::HiDpi::GetDpiForWindow,
    UI::Input::KeyboardAndMouse::SetFocus, UI::WindowsAndMessaging::*};

pub const EXTENSIONS: &[&str] = &["txt", "md", "log", "csv", "json", "xml", "yaml", "yml", "toml", "ini", "rs",
    "py", "js", "ts", "html", "css", "c", "cpp", "h", "cs", "java", "sql", "ps1", "bat", "sh"];

struct Text { parent: HWND, edit: HWND, font: HFONT, points: i32, size: (i32, i32) }

impl Text {
    fn set_font(&mut self) {
        unsafe {
            let old = self.font;
            self.font = bar::font(GetDpiForWindow(self.parent) as i32 * self.points / 72, "Consolas");
            SendMessageW(self.edit, WM_SETFONT, WPARAM(self.font.0 as usize), LPARAM(1));
            let _ = DeleteObject(old);
        }
    }
}

impl View for Text {
    fn size(&self) -> (i32, i32) { self.size }
    fn layout(&mut self, r: RECT) {
        unsafe { let _ = MoveWindow(self.edit, r.left + 12, r.top + 12, r.right - r.left - 24, r.bottom - r.top - 12, true); }
    }
    fn controls(&self) -> Vec<Item> {
        vec![Item::Button("\u{E71F}", Action::ZoomOut), Item::Button("\u{E8A3}", Action::ZoomIn)]
    }
    fn action(&mut self, a: Action) {
        match a { Action::ZoomIn => self.points += 1, Action::ZoomOut => self.points -= 1, _ => return }
        self.points = self.points.clamp(6, 40);
        self.set_font();
    }
    fn event(&mut self, msg: u32, _: WPARAM, _: LPARAM) {
        if msg == WM_SETFOCUS { unsafe { let _ = SetFocus(self.edit); } }
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        unsafe { let _ = DestroyWindow(self.edit); let _ = DeleteObject(self.font); }
    }
}

pub fn open(parent: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
    let mut data = Vec::new();
    if let Ok(f) = std::fs::File::open(path) { let _ = f.take(1_000_000).read_to_end(&mut data); }
    let content = String::from_utf8_lossy(&data).replace("\r\n", "\n").replace('\n', "\r\n");
    let edit = child(parent, w!("EDIT"), 0x0004 | 0x0040 | 0x0800 | 0x0020_0000)?;
    unsafe { SetWindowTextW(edit, &HSTRING::from(content))?; }
    let mut text = Text { parent, edit, font: HFONT::default(), points: 11, size: (max.0 * 2 / 3, max.1) };
    text.set_font();
    Ok(Box::new(text))
}
