use super::{bar::{Action, Item}, fail, image::{self, Image}, View};
use resvg::tiny_skia::Pixmap;
use std::path::Path;
use windows::core::{Interface, Result, HSTRING};
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Foundation::IAsyncOperation;
use windows::Storage::{StorageFile, Streams::{DataReader, InMemoryRandomAccessStream}};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

pub const EXTENSIONS: &[&str] = &["pdf"];

struct Doc(PdfDocument);
// Windows.Data.Pdf es "agile": se puede usar desde cualquier hilo
unsafe impl Send for Doc {}
unsafe impl Sync for Doc {}

impl Doc {
    fn load(path: &Path) -> Result<Doc> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.get()?;
        Ok(Doc(PdfDocument::LoadFromFileAsync(&file)?.get()?))
    }

    fn render(&self, index: u32, max: (i32, i32)) -> Result<Vec<u8>> {
        let page = self.0.GetPage(index)?;
        let s = page.Size()?;
        let k = (max.0 as f32 / s.Width).min(max.1 as f32 / s.Height);
        let options = PdfPageRenderOptions::new()?;
        options.SetDestinationWidth((s.Width * k) as u32)?;
        options.SetDestinationHeight((s.Height * k) as u32)?;
        let stream = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&stream, &options)?.get()?;
        let len = stream.Size()? as u32;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        reader.LoadAsync(len)?.cast::<IAsyncOperation<u32>>()?.get()?;
        let mut data = vec![0; len as usize];
        reader.ReadBytes(&mut data)?;
        Ok(data)
    }
}

// WinRT en otro hilo para evitar bloqueos en el hilo de la ventana
fn background<T: Send>(f: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|s| s.spawn(f).join()).map_err(|_| fail("error en PDF"))?
}

fn draw(doc: &Doc, page: u32, max: (i32, i32)) -> Result<Image> {
    let png = background(|| doc.render(page, max))?;
    image::from_pixmap(&Pixmap::decode_png(&png).map_err(fail)?)
}

struct Pdf { doc: Doc, page: u32, count: u32, max: (i32, i32), zoom: f32, image: Image }

impl Pdf {
    fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(0.25, 8.0);
        self.image.set_zoom(self.zoom);
    }

    fn go(&mut self, step: i32) {
        let next = (self.page as i32 + step).clamp(0, self.count as i32 - 1) as u32;
        if next == self.page { return; }
        if let Ok(mut image) = draw(&self.doc, next, self.max) {
            image.area = self.image.area;
            image.set_zoom(self.zoom);
            self.image = image;
            self.page = next;
        }
    }
}

impl View for Pdf {
    fn size(&self) -> (i32, i32) { self.image.size() }
    fn layout(&mut self, r: RECT) { self.image.area = r; }
    fn paint(&self, dc: HDC) { self.image.paint(dc) }
    fn controls(&self) -> Vec<Item> {
        vec![Item::Button("\u{E71F}", Action::ZoomOut),
             Item::Button("\u{E8A3}", Action::ZoomIn),
             Item::Button("\u{E76B}", Action::Prev),
             Item::Label(format!("{} / {}", self.page + 1, self.count)),
             Item::Button("\u{E76C}", Action::Next)]
    }
    fn action(&mut self, a: Action) {
        match a {
            Action::ZoomIn => self.zoom_by(1.25),
            Action::ZoomOut => self.zoom_by(0.8),
            Action::Prev => self.go(-1),
            Action::Next => self.go(1),
            _ => {}
        }
    }
    fn pans(&self) -> bool { self.zoom > 1.0 }
    fn event(&mut self, msg: u32, w: WPARAM, l: LPARAM) {
        if matches!(msg, WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP) {
            self.image.event(msg, w, l);
        }
        match (msg, w.0 as u16) {
            (WM_MOUSEWHEEL, _) => self.go(if ((w.0 >> 16) as i16) > 0 { -1 } else { 1 }),
            (WM_KEYDOWN, 0x22 | 0x27 | 0x28) => self.go(1),
            (WM_KEYDOWN, 0x21 | 0x25 | 0x26) => self.go(-1),
            _ => {}
        }
    }
}

pub fn open(_: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
    let doc = background(|| Doc::load(path))?;
    let count = doc.0.PageCount()?;
    let image = draw(&doc, 0, max)?;
    Ok(Box::new(Pdf { doc, page: 0, count, max, zoom: 1.0, image }))
}
