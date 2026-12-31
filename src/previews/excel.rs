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
        let start_col = range.start().map_or(0, |s| s.1 as usize);
        let width = range.width();
        let row_count = range.height().min(100_000);
        let header = (0..width).map(|i| letters(start_col + i)).collect();
        // Se conserva el rango tipado de Calamine y solo se convierten a String las
        // filas que el ListView solicita. La caché de Table retiene como máximo 128.
        Ok(Grid::lazy(header, row_count, move |row_index| {
            if row_index >= row_count { return None; }
            Some((0..width)
                .map(|column| range.get((row_index, column)).map(cell).unwrap_or_default())
                .collect())
        }))
    }))
}
