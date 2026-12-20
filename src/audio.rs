//! Audio playback using the vendored, cross-platform miniaudio C library.
//!
//! The original DIG tracks are 8-bit unsigned mono PCM at 11025 Hz.  This
//! module mixes the current music track and all active one-shot SFX voices in
//! a native audio callback.  There is no external SDL/SDL2 runtime dependency
//! on Linux, Windows, or macOS.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use crate::assets::Assets;

const OUTPUT_RATE: u32 = 11025;
const MAX_VOICES: usize = 8;

extern "C" {
    fn ke_audio_start(
        sample_rate: u32,
        channels: u32,
        callback: extern "C" fn(*mut c_void, *mut f32, u32),
        user: *mut c_void,
    ) -> *mut c_void;
    fn ke_audio_stop(handle: *mut c_void);
}

struct Track {
    data: Vec<u8>,
    looped: bool,
}

struct Voice {
    sfx_idx: usize,
    pos: usize,
}

struct AudioState {
    tracks: HashMap<String, Track>,
    current: Option<String>,
    music_pos: usize,
    muted: bool,
    paused: bool,
    music_muted: bool,
    sfx_muted: bool,
    music_volume: u8,
    sfx_volume: u8,
    sfx: Vec<Vec<u8>>,
    voices: Vec<Voice>,
}

pub struct AudioSys {
    handle: Option<*mut c_void>,
    /// Raw `Arc<Mutex<AudioState>>` pointer handed to the C callback. Reclaimed
    /// in `Drop` after the device has been stopped.
    callback_state: Option<*mut c_void>,
    state: Arc<Mutex<AudioState>>,
}

extern "C" fn audio_callback(user: *mut c_void, output: *mut f32, frame_count: u32) {
    if user.is_null() || output.is_null() {
        return;
    }
    unsafe {
        let state_ptr = user as *const Mutex<AudioState>;
        let Ok(mut st) = (&*state_ptr).lock() else {
            for i in 0..frame_count as usize {
                *output.add(i) = 0.0;
            }
            return;
        };
        let out = std::slice::from_raw_parts_mut(output, frame_count as usize);
        if st.muted || st.paused {
            out.fill(0.0);
            return;
        }

        let music_gain = if st.music_muted { 0.0 } else { st.music_volume as f32 / 100.0 };
        let sfx_gain = if st.sfx_muted { 0.0 } else { st.sfx_volume as f32 / 100.0 };

        let state_ref = &mut *st;
        let tracks = &state_ref.tracks;
        // Resolve the current music track once per callback instead of doing
        // a HashMap lookup and string hash for every PCM sample.
        let current_track = state_ref.current.as_deref().and_then(|name| tracks.get(name));
        let (music_data, music_looped): (&[u8], bool) = match current_track {
            Some(track) => (track.data.as_slice(), track.looped),
            None => (&[], false),
        };
        let voices = &mut state_ref.voices;
        let sfx = &state_ref.sfx;
        let mut music_pos = state_ref.music_pos;

        for sample in out.iter_mut() {
            let mut music_delta = 0i32;

            if !music_data.is_empty() {
                if music_pos < music_data.len() {
                    music_delta += music_data[music_pos] as i32 - 128;
                    music_pos += 1;
                    if music_pos >= music_data.len() && music_looped {
                        music_pos = 0;
                    }
                } else if music_looped {
                    music_pos = 1.min(music_data.len());
                    music_delta += music_data[0] as i32 - 128;
                }
            }

            let mut sfx_delta = 0i32;
            let mut vi = 0;
            while vi < voices.len() {
                let voice = &voices[vi];
                let data = &sfx[voice.sfx_idx];
                if voice.pos < data.len() {
                    sfx_delta += data[voice.pos] as i32 - 128;
                    voices[vi].pos += 1;
                    vi += 1;
                } else {
                    voices.remove(vi);
                }
            }

            let mixed = music_delta as f32 * music_gain + sfx_delta as f32 * sfx_gain;
            *sample = (mixed / 128.0).clamp(-1.0, 1.0);
        }
        state_ref.music_pos = music_pos;
    }
}

impl AudioSys {
    pub fn new(assets: &Assets) -> Self {
        let mut tracks = HashMap::new();
        for (name, pcm, looped) in &assets.music {
            tracks.insert(name.clone(), Track { data: pcm.clone(), looped: *looped });
        }
        let state = Arc::new(Mutex::new(AudioState {
            tracks,
            current: None,
            music_pos: 0,
            muted: false,
            paused: false,
            music_muted: false,
            sfx_muted: false,
            music_volume: 100,
            sfx_volume: 100,
            sfx: assets.sfx.clone(),
            voices: Vec::new(),
        }));

        let callback_state = Arc::into_raw(Arc::clone(&state)) as *mut c_void;
        let handle = unsafe { ke_audio_start(OUTPUT_RATE, 1, audio_callback, callback_state) };
        if handle.is_null() {
            // No audio device available: reclaim the callback Arc and run silent.
            unsafe { let _ = Arc::from_raw(callback_state as *const Mutex<AudioState>); }
            AudioSys { handle: None, callback_state: None, state }
        } else {
            AudioSys { handle: Some(handle), callback_state: Some(callback_state), state }
        }
    }

    pub fn play(&mut self, name: &str) {
        if let Ok(mut st) = self.state.lock() {
            if st.current.as_deref() == Some(name) {
                return;
            }
            st.current = Some(name.to_string());
            st.music_pos = 0;
            st.voices.clear();
        }
    }

    #[allow(dead_code)]
    pub fn current_track(&self) -> Option<String> {
        self.state.lock().ok().and_then(|st| st.current.clone())
    }

    /// True when the current track is a non-looping one and has reached its
    /// end (used to switch from the level jingle to the gameplay loop).
    pub fn music_finished(&self) -> bool {
        self.state.lock().map(|st| match st.current.as_deref() {
            Some(name) => st.tracks.get(name).map_or(false, |t| !t.looped && st.music_pos >= t.data.len()),
            None => false,
        }).unwrap_or(false)
    }

    /// Play a one-shot SFX by its original 1-based KE_MAIN.DIG track id.
    pub fn play_sfx(&mut self, id: u16) {
        if id == 0 { return; }
        let Ok(mut st) = self.state.lock() else { return; };
        if st.muted || st.paused || st.sfx_muted || st.sfx_volume == 0 { return; }
        let idx = id as usize - 1;
        if idx >= st.sfx.len() || st.sfx[idx].is_empty() { return; }
        if st.voices.len() >= MAX_VOICES { return; }
        st.voices.push(Voice { sfx_idx: idx, pos: 0 });
    }

    #[allow(dead_code)]
    pub fn stop(&mut self) {
        if let Ok(mut st) = self.state.lock() {
            st.current = None;
            st.music_pos = 0;
            st.voices.clear();
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        if let Ok(mut st) = self.state.lock() {
            st.muted = muted;
            if muted {
                st.voices.clear();
            }
        }
    }

    pub fn muted(&self) -> bool {
        self.state.lock().map(|st| st.muted).unwrap_or(false)
    }

    pub fn set_music_volume(&mut self, volume: u8) {
        if let Ok(mut st) = self.state.lock() {
            st.music_volume = volume.min(100);
        }
    }

    #[allow(dead_code)]
    pub fn music_volume(&self) -> u8 {
        self.state.lock().map(|st| st.music_volume).unwrap_or(100)
    }

    pub fn set_sfx_volume(&mut self, volume: u8) {
        if let Ok(mut st) = self.state.lock() {
            st.sfx_volume = volume.min(100);
        }
    }

    #[allow(dead_code)]
    pub fn sfx_volume(&self) -> u8 {
        self.state.lock().map(|st| st.sfx_volume).unwrap_or(100)
    }

    pub fn set_music_muted(&mut self, muted: bool) {
        if let Ok(mut st) = self.state.lock() {
            st.music_muted = muted;
        }
    }

    #[allow(dead_code)]
    pub fn music_muted(&self) -> bool {
        self.state.lock().map(|st| st.music_muted).unwrap_or(false)
    }

    pub fn set_sfx_muted(&mut self, muted: bool) {
        if let Ok(mut st) = self.state.lock() {
            st.sfx_muted = muted;
            if muted {
                st.voices.clear();
            }
        }
    }

    #[allow(dead_code)]
    pub fn sfx_muted(&self) -> bool {
        self.state.lock().map(|st| st.sfx_muted).unwrap_or(false)
    }

    #[allow(dead_code)]
    pub fn set_paused(&mut self, paused: bool) {
        if let Ok(mut st) = self.state.lock() {
            st.paused = paused;
        }
    }

    /// Audio is driven by the native callback; kept for the main loop API.
    pub fn update(&mut self) {}
}

impl Drop for AudioSys {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            unsafe { ke_audio_stop(handle); }
        }
        if let Some(user) = self.callback_state.take() {
            unsafe { let _ = Arc::from_raw(user as *const Mutex<AudioState>); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;

    #[test]
    fn audio_initializes_and_shuts_down() {
        let assets = Assets::test_assets();
        let mut audio = AudioSys::new(&assets);
        audio.play("menu");
        audio.play_sfx(1);
        audio.set_muted(true);
        assert!(audio.muted());
        audio.set_muted(false);
        audio.set_music_volume(40);
        audio.set_sfx_volume(70);
        assert_eq!(audio.music_volume(), 40);
        assert_eq!(audio.sfx_volume(), 70);
        audio.set_music_muted(true);
        audio.set_sfx_muted(true);
        assert!(audio.music_muted());
        assert!(audio.sfx_muted());
        audio.update();
        drop(audio);
    }
}
