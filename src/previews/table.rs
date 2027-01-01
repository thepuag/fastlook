use super::{bar::{Action, Item}, child, fail, View};
use windows::core::{w, Result, PWSTR};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, System::{DataExchange::*, Memory::*},
    UI::{Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*}};


pub struct Grid { pub header: Vec<String>, pub rows: Vec<Vec<String>> }
pub type Loader = Box<dyn FnMut(&str) -> Result<Grid>>;

struct Table {
    parent: HWND, list: HWND, font: HFONT, index: usize,
    names: Vec<String>, load: Loader, grid: Grid, size: (i32, i32),
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

unsafe fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    SendMessageW(h, msg, WPARAM(w), LPARAM(l)).0
}

impl Table {
    unsafe fn fill(&mut self, index: usize) {
        let Some(name) = self.names.get(index) else { return };
        self.index = index;
        send(self.list, LVM_SETITEMCOUNT, 0, 0);
        self.grid = (self.load)(name).unwrap_or_else(|e| Grid { header: vec!["Error".into()], rows: vec![vec![e.message()]] });
        while send(self.list, LVM_DELETECOLUMN, 0, 0) != 0 {}
        let width = GetDpiForWindow(self.parent) as i32 * 130 / 96;
        for (i, title) in self.grid.header.iter().enumerate() {
            let mut text = wide(title);
            let col = LVCOLUMNW { mask: LVCF_TEXT | LVCF_WIDTH, cx: width, pszText: PWSTR(text.as_mut_ptr()), ..Default::default() };
            send(self.list, LVM_INSERTCOLUMNW, i, &col as *const _ as isize);
        }
        send(self.list, LVM_SETITEMCOUNT, self.grid.rows.len(), 0);
    }

    // copia las filas seleccionadas separadas por tabuladores
    unsafe fn copy(&self) -> Result<()> {
        let (mut text, mut i) = (String::new(), -1isize);
        loop {
            i = send(self.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            if i < 0 { break; }
            if let Some(r) = self.grid.rows.get(i as usize) { text += &r.join("\t"); text += "\r\n"; }
        }
        let data = wide(&text);
        OpenClipboard(self.parent)?;
        let result = (|| -> Result<()> {
            EmptyClipboard()?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(mem) as *mut u16, data.len());
            let _ = GlobalUnlock(mem);
            SetClipboardData(13, HANDLE(mem.0))?;
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

impl View for Table {
    fn size(&self) -> (i32, i32) { self.size }
    fn layout(&mut self, r: RECT) {
        unsafe { let _ = MoveWindow(self.list, r.left + 8, r.top + 8, r.right - r.left - 16, r.bottom - r.top - 8, true); }
    }
    fn controls(&self) -> Vec<Item> {
        let name = self.names.get(self.index).cloned().unwrap_or_default();
        vec![Item::Button("\u{E76B}", Action::Prev),
             Item::Label(format!("{name}  {}/{}", self.index + 1, self.names.len())),
             Item::Button("\u{E76C}", Action::Next)]
    }
    fn action(&mut self, a: Action) {
        let next = match a {
            Action::Prev => self.index.saturating_sub(1),
            Action::Next => (self.index + 1).min(self.names.len() - 1),
            _ => return,
        };
        unsafe { self.fill(next); }
    }
    fn event(&mut self, msg: u32, _: WPARAM, l: LPARAM) {
        unsafe {
            if msg == WM_SETFOCUS {
                let _ = SetFocus(self.list);
            } else if msg == WM_NOTIFY {
                let header = &*(l.0 as *const NMHDR);
                if header.hwndFrom != self.list { return; }
                if header.code == LVN_GETDISPINFOW {
                    let item = &mut (*(l.0 as *mut NMLVDISPINFOW)).item;
                    let max = item.cchTextMax as usize;
                    if item.mask.0 & LVIF_TEXT.0 == 0 || max == 0 { return; }
                    let cell = self.grid.rows.get(item.iItem as usize)
                        .and_then(|r| r.get(item.iSubItem as usize)).map_or("", |s| s.as_str());
                    let out = std::slice::from_raw_parts_mut(item.pszText.0, max);
                    let mut n = 0;
                    for (d, s) in out[..max - 1].iter_mut().zip(cell.encode_utf16()) { *d = s; n += 1; }
                    out[n] = 0;
                } else if header.code == LVN_KEYDOWN && GetKeyState(VK_CONTROL.0 as i32) < 0 {
                    let key = (*(l.0 as *const NMLVKEYDOWN)).wVKey;
                    if key == b'C' as u16 { let _ = self.copy(); }
                    if key == b'A' as u16 {
                        let mut all = LVITEMW { state: LVIS_SELECTED, stateMask: LVIS_SELECTED, ..Default::default() };
                        send(self.list, LVM_SETITEMSTATE, usize::MAX, &mut all as *mut _ as isize);
                    }
                }
            }
        }
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.list);
            let _ = DeleteObject(self.font);
        }
    }
}

pub fn open(parent: HWND, max: (i32, i32), names: Vec<String>, load: Loader) -> Result<Box<dyn View>> {
    if names.is_empty() { return Err(fail("sin tablas")); }
    let list = child(parent, w!("SysListView32"), 0x0001 | 0x0008 | 0x1000)?; // tabla virtual
    unsafe {
        let mut lf = LOGFONTW { lfHeight: -(GetDpiForWindow(parent) as i32 * 10 / 72), ..Default::default() };
        for (d, s) in lf.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) { *d = s; }
        let font = CreateFontIndirectW(&lf);
        send(list, WM_SETFONT, font.0 as usize, 1);
        send(list, 0x1001, 0, 0x1E1E1E); // fondo oscuro
        send(list, 0x1026, 0, 0x1E1E1E);
        send(list, 0x1024, 0, 0xDDDDDD);
        send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, 0x1 | 0x20 | 0x10000);
        let grid = Grid { header: Vec::new(), rows: Vec::new() };
        let mut table = Table { parent, list, font, index: 0, names, load, grid, size: max };
        table.fill(0);
        Ok(Box::new(table))
    }
}
