use super::{child, View};
use std::{io::Read, path::Path};
use windows::core::{w, Result, HSTRING};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::HiDpi::GetDpiForWindow,
    UI::Input::KeyboardAndMouse::SetFocus, UI::WindowsAndMessaging::*};

pub const EXTENSIONS: &[&str] = &["txt", "md", "log", "csv", "json", "xml", "yaml", "yml", "toml", "ini", "rs",
    "py", "js", "ts", "html", "css", "c", "cpp", "h", "cs", "java", "sql", "ps1", "bat", "sh"];

struct Text { edit: HWND, font: HFONT, size: (i32, i32) }

impl View for Text {
    fn size(&self) -> (i32, i32) { self.size }
    fn layout(&mut self, w: i32, h: i32) {
        unsafe { let _ = MoveWindow(self.edit, 12, 12, w - 24, h - 24, true); }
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
    let text = String::from_utf8_lossy(&data).replace("\r\n", "\n").replace('\n', "\r\n");
    drop(data);
    // multilínea | autoscroll | solo lectura | barra vertical
    let edit = child(parent, w!("EDIT"), 0x0004 | 0x0040 | 0x0800 | 0x0020_0000)?;
    unsafe {
        let mut lf = LOGFONTW { lfHeight: -(GetDpiForWindow(parent) as i32 * 11 / 72), ..Default::default() };
        for (d, s) in lf.lfFaceName.iter_mut().zip("Consolas".encode_utf16()) { *d = s; }
        let font = CreateFontIndirectW(&lf);
        SendMessageW(edit, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        SetWindowTextW(edit, &HSTRING::from(text))?;
        Ok(Box::new(Text { edit, font, size: (max.0 * 3 / 4, max.1) }))
    }
}
