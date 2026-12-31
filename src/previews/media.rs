use super::{child, View};
use crate::controls::{self, Action, Model};
use std::path::Path;
use windows::core::{w, Error, Result, GUID, HSTRING, PROPVARIANT};
use windows::Win32::{
    Foundation::*,
    Media::MediaFoundation::*,
    UI::WindowsAndMessaging::*,
};

pub const EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "avi", "wmv", "mkv", "mp3", "wav", "m4a", "aac", "flac", "wma"];
const AUDIO: &[&str] = &["mp3", "wav", "m4a", "aac", "flac", "wma"];

struct Media {
    player: IMFPMediaPlayer,
    parent: HWND,
    screen: HWND,
    size: (i32, i32),
}

fn time(v: Result<PROPVARIANT>) -> i64 {
    v.ok().and_then(|p| i64::try_from(&p).ok()).unwrap_or(0)
}

impl View for Media {
    fn size(&self) -> (i32, i32) { self.size }

    fn layout(&mut self, w: i32, h: i32) {
        unsafe {
            let _ = MoveWindow(self.screen, 0, 0, w, h, true);
            let _ = self.player.UpdateVideo();
        }
    }

    fn event(&mut self, msg: u32, _: WPARAM, _: LPARAM) {
        if msg == WM_TIMER {
            // La posición y el volumen solo afectan a la barra, no al fotograma de vídeo.
            unsafe { controls::invalidate_bar(self.parent, false); }
        }
    }

    fn control_model(&self) -> Model {
        let kind = GUID::zeroed();
        unsafe {
            let duration = time(self.player.GetDuration(&kind));
            let position = time(self.player.GetPosition(&kind));
            let ratio = if duration > 0 { position as f32 / duration as f32 } else { 0.0 };
            let playing = self.player.GetState() == Ok(MFP_MEDIAPLAYER_STATE_PLAYING);
            let volume = self.player.GetVolume().unwrap_or(1.0);
            Model::Media { playing, position: ratio, volume }
        }
    }

    fn control_action(&mut self, action: Action) {
        unsafe {
            match action {
                Action::TogglePlay => {
                    if self.player.GetState() == Ok(MFP_MEDIAPLAYER_STATE_PLAYING) {
                        let _ = self.player.Pause();
                    } else {
                        let _ = self.player.Play();
                    }
                }
                Action::SetVolume(value) => { let _ = self.player.SetVolume(value.clamp(0.0, 1.0)); }
                Action::Seek(value) => {
                    let kind = GUID::zeroed();
                    let duration = time(self.player.GetDuration(&kind));
                    if duration > 0 {
                        let target = (duration as f64 * value.clamp(0.0, 1.0) as f64) as i64;
                        let _ = self.player.SetPosition(&kind, &PROPVARIANT::from(target));
                    }
                }
                _ => {}
            }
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
    unsafe {
        let mut player = None;
        // Media Foundation: decodificación nativa, con GPU cuando el códec lo permite.
        MFPCreateMediaPlayer(&HSTRING::from(path.as_os_str()), true, Default::default(),
            None::<&IMFPMediaPlayerCallback>, screen, Some(&mut player))?;
        let player = player.ok_or(Error::from(E_FAIL))?;
        let size = if AUDIO.contains(&ext.as_str()) { ((max.0 / 2).max(320), 8) } else { max };
        SetTimer(parent, 1, 200, None);
        Ok(Box::new(Media { player, parent, screen, size }))
    }
}
