use super::{fail, table::{self, Grid}, View};
use rusqlite::{types::ValueRef, Connection, OpenFlags};
use std::path::Path;
use windows::core::Result;
use windows::Win32::Foundation::HWND;

pub const EXTENSIONS: &[&str] = &["db", "db3", "sqlite", "sqlite3"];

fn tables(db: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut q = db.prepare("SELECT name FROM sqlite_master WHERE type IN ('table','view') ORDER BY name")?;
    let names: rusqlite::Result<Vec<String>> = q.query_map([], |r| r.get(0))?.collect();
    names
}

fn read(db: &Connection, table: &str) -> rusqlite::Result<Grid> {
    let mut q = db.prepare(&format!("SELECT * FROM \"{}\" LIMIT 10000", table.replace('"', "\"\"")))?;
    let header: Vec<String> = q.column_names().into_iter().map(String::from).collect();
    let n = header.len();
    let mut cursor = q.query([])?;
    let mut rows = Vec::new();
    while let Some(r) = cursor.next()? {
        rows.push((0..n).map(|i| Ok(match r.get_ref(i)? {
            ValueRef::Null => "NULL".into(),
            ValueRef::Integer(v) => v.to_string(),
            ValueRef::Real(v) => v.to_string(),
            ValueRef::Text(v) => String::from_utf8_lossy(v).into_owned(),
            ValueRef::Blob(v) => format!("<BLOB {} bytes>", v.len()),
        })).collect::<rusqlite::Result<_>>()?);
    }
    Ok(Grid::from_rows(header, rows))
}

pub fn open(parent: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
    // solo lectura: nunca modifica tu base de datos
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(fail)?;
    let names = tables(&db).map_err(fail)?;
    table::open(parent, max, names, Box::new(move |name| read(&db, name).map_err(fail)))
}
