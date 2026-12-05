//! Is the PC playing audio? Samples the peak meter of every active,
//! non-system audio session on the default output.

use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia,
    eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::Foundation::S_OK;
use windows::core::Interface;

/// Peak level below which a session counts as silent. Paused players and
/// muted tabs report exactly 0; quiet music sits well above this.
pub const SILENCE: f32 = 0.003;

pub struct Meter {
    enumerator: IMMDeviceEnumerator,
}

impl Meter {
    /// Needs COM initialised on the calling thread.
    pub fn new() -> windows::core::Result<Self> {
        Ok(Self {
            enumerator: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? },
        })
    }

    /// Loudest current peak across app sessions, 0.0–1.0.
    pub fn peak(&self) -> f32 {
        self.try_peak().unwrap_or(0.0)
    }

    fn try_peak(&self) -> windows::core::Result<f32> {
        // The default device can change at any time, so look it up each sample.
        let device = unsafe { self.enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)? };
        let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None)? };
        let sessions = unsafe { manager.GetSessionEnumerator()? };
        let mut loudest = 0.0f32;
        for i in 0..unsafe { sessions.GetCount()? } {
            let Ok(session) = (unsafe { sessions.GetSession(i) }) else { continue };
            if unsafe { session.GetState() }.ok() != Some(AudioSessionStateActive) {
                continue;
            }
            let Ok(session2) = session.cast::<IAudioSessionControl2>() else { continue };
            // Notification dings live in the system sounds session.
            if unsafe { session2.IsSystemSoundsSession() } == S_OK {
                continue;
            }
            let Ok(meter) = session.cast::<IAudioMeterInformation>() else { continue };
            if let Ok(peak) = unsafe { meter.GetPeakValue() } {
                loudest = loudest.max(peak);
            }
        }
        Ok(loudest)
    }
}

/// Turns noisy peak samples into a stable playing/quiet signal.
#[derive(Debug)]
pub struct Debounce {
    playing: bool,
    streak: u32,
    on_after: u32,
    off_after: u32,
}

impl Debounce {
    pub fn new(on_after: u32, off_after: u32) -> Self {
        Self { playing: false, streak: 0, on_after, off_after }
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    /// Feeds one sample; returns `Some(new_state)` when the state flips.
    pub fn feed(&mut self, loud: bool) -> Option<bool> {
        if loud == self.playing {
            self.streak = 0;
            return None;
        }
        self.streak += 1;
        let needed = if loud { self.on_after } else { self.off_after };
        if self.streak >= needed {
            self.playing = loud;
            self.streak = 0;
            Some(loud)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Debounce;

    #[test]
    fn short_blips_do_not_count() {
        let mut d = Debounce::new(4, 6);
        for _ in 0..3 {
            assert_eq!(d.feed(true), None);
        }
        assert_eq!(d.feed(false), None);
        assert!(!d.playing());
        for _ in 0..3 {
            d.feed(true);
        }
        assert_eq!(d.feed(true), Some(true));
        for _ in 0..5 {
            assert_eq!(d.feed(false), None);
        }
        assert_eq!(d.feed(false), Some(false));
    }
}
