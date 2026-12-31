use super::{child, fail, View};
use std::collections::VecDeque;
use windows::core::{w, Result, PWSTR};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, System::{DataExchange::*, Memory::*},
    UI::{Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*}};

const CB_ADDSTRING: u32 = 0x143;
const CB_GETCURSEL: u32 = 0x147;
const CB_SETCURSEL: u32 = 0x14E;

const ROW_CACHE_LIMIT: usize = 128;
const ROW_CACHE_CELL_LIMIT: usize = 32_768;
type RowLoader = Box<dyn FnMut(usize) -> Option<Vec<String>>>;

pub struct Grid {
    pub header: Vec<String>,
    // Las tablas SQLite pueden usar filas materializadas; Excel convierte filas bajo demanda.
    pub rows: Vec<Vec<String>>,
    total_rows: usize,
    row_loader: Option<RowLoader>,
    row_cache: VecDeque<(usize, Vec<String>)>,
}

impl Grid {
    pub fn from_rows(header: Vec<String>, rows: Vec<Vec<String>>) -> Self {
        let total_rows = rows.len();
        Self { header, rows, total_rows, row_loader: None, row_cache: VecDeque::new() }
    }

    pub fn lazy(
        header: Vec<String>,
        total_rows: usize,
        loader: impl FnMut(usize) -> Option<Vec<String>> + 'static,
    ) -> Self {
        Self {
            header,
            rows: Vec::new(),
            total_rows,
            row_loader: Some(Box::new(loader)),
            row_cache: VecDeque::with_capacity(ROW_CACHE_LIMIT),
        }
    }

    pub fn row_count(&self) -> usize { self.total_rows }

    pub fn row(&mut self, index: usize) -> Option<&[String]> {
        if self.row_loader.is_none() {
            return self.rows.get(index).map(Vec::as_slice);
        }
        if index >= self.total_rows { return None; }
        if let Some(i) = self.row_cache.iter().position(|(row, _)| *row == index) {
            return self.row_cache.get(i).map(|(_, row)| row.as_slice());
        }
        let row = (self.row_loader.as_mut()?)(index)?;
        // Limita la memoria cacheada también en hojas con muchas columnas.
        let cache_limit = (ROW_CACHE_CELL_LIMIT / self.header.len().max(1)).clamp(1, ROW_CACHE_LIMIT);
        if self.row_cache.len() >= cache_limit { self.row_cache.pop_front(); }
        self.row_cache.push_back((index, row));
        self.row_cache.back().map(|(_, row)| row.as_slice())
    }
}

pub type Loader = Box<dyn FnMut(&str) -> Result<Grid>>;

struct Table {
    parent: HWND, combo: HWND, list: HWND, font: HFONT,
    names: Vec<String>, load: Loader, grid: Grid, size: (i32, i32),
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

unsafe fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    SendMessageW(h, msg, WPARAM(w), LPARAM(l)).0
}

impl Table {
    unsafe fn fill(&mut self, index: usize) {
        let Some(name) = self.names.get(index) else { return };
        send(self.list, LVM_SETITEMCOUNT, 0, 0);
        self.grid = (self.load)(name).unwrap_or_else(|e| {
            Grid::from_rows(vec!["Error".into()], vec![vec![e.message()]])
        });
        while send(self.list, LVM_DELETECOLUMN, 0, 0) != 0 {}
        let width = GetDpiForWindow(self.parent) as i32 * 130 / 96;
        for (i, title) in self.grid.header.iter().enumerate() {
            let mut text = wide(title);
            let col = LVCOLUMNW { mask: LVCF_TEXT | LVCF_WIDTH, cx: width, pszText: PWSTR(text.as_mut_ptr()), ..Default::default() };
            send(self.list, LVM_INSERTCOLUMNW, i, &col as *const _ as isize);
        }
        send(self.list, LVM_SETITEMCOUNT, self.grid.row_count(), 0);
    }

    // copia las filas seleccionadas separadas por tabuladores
    unsafe fn copy(&mut self) -> Result<()> {
        let (mut text, mut i) = (String::new(), -1isize);
        loop {
            i = send(self.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            if i < 0 { break; }
            if let Some(r) = self.grid.row(i as usize) { text += &r.join("\t"); text += "\r\n"; }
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
    fn layout(&mut self, w: i32, h: i32) {
        unsafe {
            let bar = GetDpiForWindow(self.parent) as i32 * 40 / 96;
            let _ = MoveWindow(self.combo, 8, 6, w / 2, 400, true);
            let _ = MoveWindow(self.list, 0, bar, w, h - bar, true);
        }
    }
    fn event(&mut self, msg: u32, w: WPARAM, l: LPARAM) {
        unsafe {
            if msg == WM_SETFOCUS {
                let _ = SetFocus(self.list);
            } else if msg == WM_COMMAND && l.0 == self.combo.0 as isize && (w.0 >> 16) == 1 {
                self.fill(send(self.combo, CB_GETCURSEL, 0, 0) as usize);
                let _ = SetFocus(self.list);
            } else if msg == WM_NOTIFY {
                let header = &*(l.0 as *const NMHDR);
                if header.hwndFrom != self.list { return; }
                if header.code == LVN_GETDISPINFOW {
                    let item = &mut (*(l.0 as *mut NMLVDISPINFOW)).item;
                    let max = item.cchTextMax as usize;
                    if item.mask.0 & LVIF_TEXT.0 == 0 || max == 0 { return; }
                    let cell = self.grid.row(item.iItem as usize)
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
            let _ = DestroyWindow(self.combo);
            let _ = DestroyWindow(self.list);
            let _ = DeleteObject(self.font);
        }
    }
}

pub fn open(parent: HWND, max: (i32, i32), names: Vec<String>, load: Loader) -> Result<Box<dyn View>> {
    if names.is_empty() { return Err(fail("sin tablas")); }
    let combo = child(parent, w!("COMBOBOX"), 0x0003 | 0x0020_0000)?; // lista desplegable
    let list = child(parent, w!("SysListView32"), 0x0001 | 0x0008 | 0x1000)?; // tabla virtual
    unsafe {
        let mut lf = LOGFONTW { lfHeight: -(GetDpiForWindow(parent) as i32 * 10 / 72), ..Default::default() };
        for (d, s) in lf.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) { *d = s; }
        let font = CreateFontIndirectW(&lf);
        for h in [combo, list] { send(h, WM_SETFONT, font.0 as usize, 1); }
        send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, 0x1 | 0x20 | 0x10000);
        for name in &names { send(combo, CB_ADDSTRING, 0, wide(name).as_ptr() as isize); }
        send(combo, CB_SETCURSEL, 0, 0);
        let grid = Grid::from_rows(Vec::new(), Vec::new());
        let mut table = Table { parent, combo, list, font, names, load, grid, size: max };
        table.fill(0);
        Ok(Box::new(table))
    }
}
