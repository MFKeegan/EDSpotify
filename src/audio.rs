//! Per-app volume and level metering through the Windows mixer.
use std::collections::{HashMap, HashSet};
use windows::core::{Interface, Result, PWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;

/// Process ids of every running copy of Spotify and of Elite.
pub fn pids() -> (HashSet<u32>, HashSet<u32>) {
    let (mut spotify, mut game) = (HashSet::new(), HashSet::new());
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return (spotify, game);
        };
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&e.szExeFile[..len]);
            if name.eq_ignore_ascii_case("Spotify.exe") {
                spotify.insert(e.th32ProcessID);
            } else if name.eq_ignore_ascii_case("EliteDangerous64.exe") {
                game.insert(e.th32ProcessID);
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    (spotify, game)
}

struct Session {
    instance: String,
    /// Same across restarts of the app, which is how Windows remembers volume.
    id: String,
    volume: ISimpleAudioVolume,
    meter: IAudioMeterInformation,
    /// The user's own volume while we are holding it down.
    base: Option<f32>,
    last_set: f32,
}

pub struct Audio {
    devices: IMMDeviceEnumerator,
    spotify: Vec<Session>,
    game: Vec<IAudioMeterInformation>,
    gain: f32,
    /// Original volumes of sessions we have turned down, by session id. Kept on
    /// disk so a crash can't leave Spotify quiet.
    pub saved: HashMap<String, f32>,
    pub saved_changed: bool,
}

unsafe fn take_string(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    s
}

impl Audio {
    pub fn new(saved: HashMap<String, f32>) -> Result<Audio> {
        Ok(Audio {
            devices: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? },
            spotify: vec![],
            game: vec![],
            gain: 1.0,
            saved,
            saved_changed: false,
        })
    }

    pub fn refresh(&mut self, spotify: &HashSet<u32>, game: &HashSet<u32>) {
        let mut old = std::mem::take(&mut self.spotify);
        self.game.clear();
        if !spotify.is_empty() || !game.is_empty() {
            let _ = self.scan(spotify, game, &mut old);
        }
    }

    fn scan(
        &mut self,
        spotify: &HashSet<u32>,
        game: &HashSet<u32>,
        old: &mut Vec<Session>,
    ) -> Result<()> {
        unsafe {
            let devices = self
                .devices
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for d in 0..devices.GetCount()? {
                // One misbehaving device must not hide the others.
                let sessions = devices
                    .Item(d)
                    .and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
                    .and_then(|m| m.GetSessionEnumerator());
                let Ok(sessions) = sessions else { continue };
                for i in 0..sessions.GetCount().unwrap_or(0) {
                    let session = sessions
                        .GetSession(i)
                        .and_then(|s| s.cast::<IAudioSessionControl2>());
                    let Ok(s) = session else { continue };
                    let pid = s.GetProcessId().unwrap_or(0);
                    if game.contains(&pid) {
                        self.game.extend(s.cast::<IAudioMeterInformation>());
                    } else if spotify.contains(&pid) {
                        let _ = self.add_spotify(&s, old);
                    }
                }
            }
        }
        Ok(())
    }

    unsafe fn add_spotify(
        &mut self,
        s: &IAudioSessionControl2,
        old: &mut Vec<Session>,
    ) -> Result<()> {
        let instance = take_string(s.GetSessionInstanceIdentifier()?);
        if let Some(i) = old.iter().position(|o| o.instance == instance) {
            self.spotify.push(old.swap_remove(i));
            return Ok(());
        }
        let id = take_string(s.GetSessionIdentifier()?);
        let volume: ISimpleAudioVolume = s.cast()?;
        // Left turned down by a crash, or Spotify restarted while ducked.
        if let Some(&base) = self.saved.get(&id) {
            if volume.GetMasterVolume()? < base {
                volume.SetMasterVolume(base, std::ptr::null())?;
            }
            self.saved.remove(&id);
            self.saved_changed = true;
        }
        self.spotify.push(Session {
            instance,
            id,
            volume,
            meter: s.cast()?,
            base: None,
            last_set: 1.0,
        });
        Ok(())
    }

    pub fn spotify_peak(&self) -> f32 {
        peak(self.spotify.iter().map(|s| &s.meter))
    }

    pub fn game_peak(&self) -> f32 {
        peak(self.game.iter())
    }

    pub fn spotify_volume(&self) -> Vec<f32> {
        self.spotify
            .iter()
            .filter_map(|s| unsafe { s.volume.GetMasterVolume().ok() })
            .collect()
    }

    /// Set Spotify to `gain` times the user's own volume.
    pub fn set_gain(&mut self, gain: f32) {
        let previous = std::mem::replace(&mut self.gain, gain);
        for s in &mut self.spotify {
            if gain >= 1.0 && s.base.is_none() {
                continue;
            }
            let Ok(current) = (unsafe { s.volume.GetMasterVolume() }) else {
                continue;
            };
            let base = match s.base {
                None => current,
                // The user moved the slider while we were ducking: respect it.
                Some(_) if (current - s.last_set).abs() > 0.01 => {
                    (current / previous.max(0.01)).min(1.0)
                }
                Some(b) => b,
            };
            let target = (base * gain).clamp(0.0, 1.0);
            if (target - current).abs() > 0.0001 {
                let _ = unsafe { s.volume.SetMasterVolume(target, std::ptr::null()) };
            }
            s.last_set = target;
            if gain >= 1.0 {
                s.base = None;
                self.saved.remove(&s.id);
                self.saved_changed = true;
            } else if s.base != Some(base) {
                s.base = Some(base);
                self.saved.insert(s.id.clone(), base);
                self.saved_changed = true;
            }
        }
    }
}

fn peak<'a>(meters: impl Iterator<Item = &'a IAudioMeterInformation>) -> f32 {
    meters
        .filter_map(|m| unsafe { m.GetPeakValue().ok() })
        .fold(0.0, f32::max)
}
