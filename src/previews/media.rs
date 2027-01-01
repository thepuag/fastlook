use super::{bar::{Action, Item}, child, View};
use std::path::Path;
use windows::core::{w, Error, Result, GUID, HSTRING, PROPVARIANT};
use windows::Win32::{Foundation::*, Media::MediaFoundation::*, UI::WindowsAndMessaging::*};

pub const EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "avi", "wmv", "mkv", "mp3", "wav", "m4a", "aac", "flac", "wma"];
const AUDIO: &[&str] = &["mp3", "wav", "m4a", "aac", "flac", "wma"];

struct Media {
    player: IMFPMediaPlayer, parent: HWND, screen: HWND,
    natural: (i32, i32), max: (i32, i32), known: bool, volume: f32,
}

fn time(v: Result<PROPVARIANT>) -> i64 {
    v.ok().and_then(|p| i64::try_from(&p).ok()).unwrap_or(0)
}

impl Media {
    fn duration(&self) -> i64 { unsafe { time(self.player.GetDuration(&GUID::zeroed())) } }
}

impl View for Media {
    fn size(&self) -> (i32, i32) { self.natural }

    fn layout(&mut self, r: RECT) {
        unsafe {
            let _ = MoveWindow(self.screen, r.left, r.top, r.right - r.left, r.bottom - r.top, true);
            let _ = self.player.UpdateVideo();
        }
    }

    fn controls(&self) -> Vec<Item> {
        let playing = unsafe { self.player.GetState() } == Ok(MFP_MEDIAPLAYER_STATE_PLAYING);
        let now = unsafe { time(self.player.GetPosition(&GUID::zeroed())) };
        vec![
            Item::Button(if playing { "\u{E769}" } else { "\u{E768}" }, Action::PlayPause),
            Item::Seek(now as f32 / self.duration().max(1) as f32),
            Item::Button("\u{E767}", Action::None),
            Item::Volume(self.volume),
        ]
    }

    fn action(&mut self, a: Action) {
        unsafe {
            match a {
                Action::PlayPause => {
                    if self.player.GetState() == Ok(MFP_MEDIAPLAYER_STATE_PLAYING) { let _ = self.player.Pause(); }
                    else { let _ = self.player.Play(); }
                }
                Action::Seek(f) => {
                    let target = (self.duration() as f64 * f as f64) as i64;
                    let _ = self.player.SetPosition(&GUID::zeroed(), &PROPVARIANT::from(target));
                }
                Action::Volume(f) => { self.volume = f; let _ = self.player.SetVolume(f); }
                _ => {}
            }
        }
    }

    // cuando se conoce el tamaño del vídeo, la ventana adopta su proporción
    fn event(&mut self, msg: u32, _: WPARAM, _: LPARAM) {
        if msg != WM_TIMER || self.known || self.natural.1 == 0 { return; }
        let mut s = SIZE::default();
        unsafe { let _ = self.player.GetNativeVideoSize(Some(&mut s), None); }
        if s.cx > 0 && s.cy > 0 {
            self.natural = (self.max.1 * s.cx / s.cy, self.max.1);
            self.known = true;
        }
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(self.parent, 1);
            let _ = self.player.Shutdown();
            let _ = DestroyWindow(self.screen);
        }
    }
}

pub fn open(parent: HWND, path: &Path, max: (i32, i32)) -> Result<Box<dyn View>> {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let screen = child(parent, w!("STATIC"), 0)?;
    let natural = if AUDIO.contains(&ext.as_str()) { (max.0 / 3, 0) } else { (max.0, max.0 * 9 / 16) };
    unsafe {
        let mut player = None;
        MFPCreateMediaPlayer(&HSTRING::from(path.as_os_str()), true, Default::default(),
            None::<&IMFPMediaPlayerCallback>, screen, Some(&mut player))?;
        let player = player.ok_or(Error::from(E_FAIL))?;
        SetTimer(parent, 1, 200, None);
        Ok(Box::new(Media { player, parent, screen, natural, max, known: false, volume: 1.0 }))
    }
}
