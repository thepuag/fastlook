use super::{child, View};
use std::path::Path;
use windows::core::{w, Error, Result, GUID, HSTRING, PROPVARIANT};
use windows::Win32::{Foundation::*, Media::MediaFoundation::*, UI::HiDpi::GetDpiForWindow,
    UI::Input::KeyboardAndMouse::GetCapture, UI::WindowsAndMessaging::*};

pub const EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "avi", "wmv", "mkv", "mp3", "wav", "m4a", "aac", "flac", "wma"];
const AUDIO: &[&str] = &["mp3", "wav", "m4a", "aac", "flac", "wma"];
const TBM_GETPOS: u32 = 0x400;
const TBM_SETPOS: u32 = 0x405;
const TBM_SETRANGEMAX: u32 = 0x408;

struct Media {
    player: IMFPMediaPlayer,
    parent: HWND, screen: HWND, button: HWND, seek: HWND, volume: HWND,
    size: (i32, i32), bar: i32,
}

fn time(v: Result<PROPVARIANT>) -> i64 {
    v.ok().and_then(|p| i64::try_from(&p).ok()).unwrap_or(0)
}

unsafe fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    SendMessageW(h, msg, WPARAM(w), LPARAM(l)).0
}

impl View for Media {
    fn size(&self) -> (i32, i32) { self.size }

    fn layout(&mut self, w: i32, h: i32) {
        let (b, y, c) = (self.bar, h - self.bar + 6, self.bar - 12);
        unsafe {
            let _ = MoveWindow(self.screen, 0, 0, w, h - b, true);
            let _ = MoveWindow(self.button, 8, y, b, c, true);
            let _ = MoveWindow(self.seek, b + 16, y, w - b * 4 - 32, c, true);
            let _ = MoveWindow(self.volume, w - b * 3 - 8, y, b * 3, c, true);
            let _ = self.player.UpdateVideo();
        }
    }

    fn event(&mut self, msg: u32, _: WPARAM, l: LPARAM) {
        let from = HWND(l.0 as _);
        let kind = GUID::zeroed(); // posiciones en unidades de 100 ns
        unsafe {
            let duration = time(self.player.GetDuration(&kind));
            if msg == WM_COMMAND && from == self.button {
                if self.player.GetState() == Ok(MFP_MEDIAPLAYER_STATE_PLAYING) { let _ = self.player.Pause(); }
                else { let _ = self.player.Play(); }
            } else if msg == WM_HSCROLL && from == self.volume {
                let _ = self.player.SetVolume(send(from, TBM_GETPOS, 0, 0) as f32 / 100.0);
            } else if msg == WM_HSCROLL && from == self.seek && duration > 0 {
                let target = duration * send(from, TBM_GETPOS, 0, 0) as i64 / 1000;
                let _ = self.player.SetPosition(&kind, &PROPVARIANT::from(target));
            } else if msg == WM_TIMER && duration > 0 && GetCapture() != self.seek {
                let now = time(self.player.GetPosition(&kind));
                send(self.seek, TBM_SETPOS, 1, (now * 1000 / duration) as isize);
            }
        }
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(self.parent, 1);
            let _ = self.player.Shutdown();
            for h in [self.screen, self.button, self.seek, self.volume] { let _ = DestroyWindow(h); }
        }
    }
}

pub fn open(parent: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let screen = child(parent, w!("STATIC"), 0)?;
    let button = child(parent, w!("BUTTON"), 0)?;
    let seek = child(parent, w!("msctls_trackbar32"), 0x10)?; // sin marcas
    let volume = child(parent, w!("msctls_trackbar32"), 0x10)?;
    unsafe {
        SetWindowTextW(button, w!("⏯"))?;
        send(seek, TBM_SETRANGEMAX, 1, 1000);
        send(volume, TBM_SETRANGEMAX, 1, 100);
        send(volume, TBM_SETPOS, 1, 100);
        let mut player = None;
        // Media Foundation: decodificación nativa, con GPU cuando el códec lo permite
        MFPCreateMediaPlayer(&HSTRING::from(path.as_os_str()), true, Default::default(),
            None::<&IMFPMediaPlayerCallback>, screen, Some(&mut player))?;
        let player = player.ok_or(Error::from(E_FAIL))?;
        let bar = GetDpiForWindow(parent) as i32 * 44 / 96;
        let size = if AUDIO.contains(&ext.as_str()) { (max.0 / 2, bar) } else { max };
        SetTimer(parent, 1, 200, None);
        Ok(Box::new(Media { player, parent, screen, button, seek, volume, size, bar }))
    }
}
