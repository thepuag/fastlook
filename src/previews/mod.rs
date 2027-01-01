use std::path::Path;
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::{Foundation::*, Graphics::Gdi::HDC, UI::WindowsAndMessaging::*};

pub mod bar;
use bar::{Action, Item};

pub trait View {
    fn size(&self) -> (i32, i32); // tamaño natural del contenido
    fn layout(&mut self, _area: RECT) {}
    fn paint(&self, _dc: HDC) {}
    fn event(&mut self, _msg: u32, _w: WPARAM, _l: LPARAM) {}
    fn controls(&self) -> Vec<Item> { Vec::new() } // botones de la barra
    fn action(&mut self, _a: Action) {}
    fn pans(&self) -> bool { false } // arrastrar mueve el contenido
}

pub fn child(parent: HWND, class: PCWSTR, style: u32) -> Result<HWND> {
    unsafe {
        CreateWindowExW(WINDOW_EX_STYLE(0), class, w!(""), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
            0, 0, 0, 0, parent, None, None, None)
    }
}

pub fn fail(e: impl std::fmt::Display) -> Error { Error::new(E_FAIL, e.to_string()) }

mod table; // vista de tabla compartida por Excel y SQLite

macro_rules! modules {
    ($($m:ident),*) => {
        $(mod $m;)*
        pub fn open(parent: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
            let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            // si un módulo falla, se muestra la miniatura o el icono
            $(if $m::EXTENSIONS.contains(&ext.as_str()) {
                return $m::open(parent, path, max).or_else(|_| image::open(parent, path, max));
            })*
            image::open(parent, path, max)
        }
    };
}
// >>> AÑADE AQUÍ TUS NUEVOS TIPOS <<<
modules!(image, svg, pdf, excel, sqlite, text, media);
