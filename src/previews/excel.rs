use super::{fail, table::{self, Grid}, View};
use calamine::{open_workbook_auto, Data, DataType, Reader};
use std::path::Path;
use windows::core::Result;
use windows::Win32::Foundation::HWND;

pub const EXTENSIONS: &[&str] = &["xlsx", "xlsm", "xlsb", "xls", "ods"];

fn letters(mut n: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 { return s; }
        n = n / 26 - 1;
    }
}

fn cell(c: &Data) -> String {
    let date = match c { Data::DateTime(_) => c.as_datetime().map(|d| d.to_string()), _ => None };
    date.unwrap_or_else(|| c.to_string())
}

pub fn open(parent: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
    let mut book = open_workbook_auto(path).map_err(fail)?;
    let names = book.sheet_names().to_owned();
    table::open(parent, max, names, Box::new(move |name| {
        let range = book.worksheet_range(name).map_err(fail)?;
        let first = range.start().map_or(0, |s| s.1 as usize);
        Ok(Grid {
            header: (0..range.width()).map(|i| letters(first + i)).collect(),
            rows: range.rows().take(100_000).map(|r| r.iter().map(cell).collect()).collect(),
        })
    }))
}
