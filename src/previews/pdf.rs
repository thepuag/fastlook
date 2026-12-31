use super::{fail, image::{self, Image}, View};
use crate::controls::{Action, Model};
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
    let pixmap = Pixmap::decode_png(&png).map_err(fail)?;
    // Libera el PNG comprimido antes de asignar el bitmap final de Windows.
    // Reduce el pico de RAM durante la apertura y al cambiar de página.
    drop(png);
    image::from_pixmap(&pixmap)
}

struct Pdf { doc: Doc, page: u32, count: u32, parent: HWND, max: (i32, i32), client: (i32, i32), image: Image }

impl Pdf {
    fn step(&mut self, step: i32) {
        if self.count == 0 { return; }
        let next = (self.page as i32 + step).clamp(0, self.count as i32 - 1) as u32;
        if next == self.page { return; }
        if let Ok(mut image) = draw(&self.doc, next, self.max) {
            image.layout(self.client.0, self.client.1);
            self.image = image;
            self.page = next;
            unsafe { let _ = InvalidateRect(self.parent, None, true); }
        }
    }
}

impl View for Pdf {
    fn size(&self) -> (i32, i32) { self.image.size() }
    fn layout(&mut self, w: i32, h: i32) {
        self.client = (w, h);
        self.image.layout(w, h);
    }
    fn paint(&self, dc: HDC) { self.image.paint(dc) }
    fn control_model(&self) -> Model { Model::Pages { page: self.page + 1, total: self.count } }
    fn control_action(&mut self, action: Action) {
        match action {
            Action::PreviousPage => self.step(-1),
            Action::NextPage => self.step(1),
            _ => {}
        }
    }
    // rueda, flechas y RePág/AvPág cambian de página.
    fn event(&mut self, msg: u32, w: WPARAM, _: LPARAM) {
        let step = match (msg, w.0 as u16) {
            (WM_MOUSEWHEEL, _) => if ((w.0 >> 16) as i16) > 0 { -1 } else { 1 },
            (WM_KEYDOWN, 0x22 | 0x27 | 0x28) => 1,
            (WM_KEYDOWN, 0x21 | 0x25 | 0x26) => -1,
            _ => return,
        };
        self.step(step);
    }
}

pub fn open(parent: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
    let doc = background(|| Doc::load(path))?;
    let count = doc.0.PageCount()?;
    let image = draw(&doc, 0, max)?;
    Ok(Box::new(Pdf { doc, page: 0, count, parent, max, client: (0, 0), image }))
}
