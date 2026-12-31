use super::{fail, image, View};
use resvg::{tiny_skia, usvg};
use std::path::Path;
use windows::core::Result;
use windows::Win32::Foundation::HWND;

pub const EXTENSIONS: &[&str] = &["svg", "svgz"];

thread_local! {
    // las fuentes se cargan una sola vez
    static OPTIONS: usvg::Options<'static> = {
        let mut o = usvg::Options::default();
        o.fontdb_mut().load_system_fonts();
        o
    };
}

pub fn open(_: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
    let data = std::fs::read(path).map_err(fail)?;
    let tree = OPTIONS.with(|o| usvg::Tree::from_data(&data, o)).map_err(fail)?;
    // El árbol ya contiene el SVG analizado: libera los bytes de origen antes del rasterizado.
    drop(data);
    let s = tree.size();
    let k = (max.0 as f32 / s.width()).min(max.1 as f32 / s.height());
    let mut pix = tiny_skia::Pixmap::new((s.width() * k) as u32, (s.height() * k) as u32)
        .ok_or_else(|| fail("SVG vacío"))?;
    pix.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pix.as_mut());
    Ok(Box::new(image::from_pixmap(&pix)?))
}
