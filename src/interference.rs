//! Radio static over the music. The static and Spotify's volume follow the same
//! surges, so that it sounds like one bad signal.
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;
use windows::core::Result;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

const RATE: u32 = 48000;
/// How much of the music the strongest surge takes away.
const DIP: f32 = 0.6;

struct Random(u32);

impl Random {
    /// 0 to 1.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }
}

/// What the main thread tells the playing thread.
#[derive(Default)]
struct Shared {
    /// Loudness from 0 to 1, as the bits of an f32.
    level: AtomicU32,
    stop: AtomicBool,
    /// Frames handed to Windows so far.
    played: AtomicU64,
}

pub struct Interference {
    intensity: f32,
    surge: f32,
    surge_target: f32,
    next_surge: f64,
    random: Random,
    player: Option<Arc<Shared>>,
}

impl Interference {
    pub fn new() -> Interference {
        Interference {
            intensity: 0.0,
            surge: 0.0,
            surge_target: 1.0,
            next_surge: 0.0,
            random: Random(0x2545_F491),
            player: None,
        }
    }

    /// Move towards `want` (0 is a clear signal, 1 the worst) and return what to
    /// multiply the music's volume by.
    pub fn step(&mut self, want: f32, volume: f32, t: f64, dt: f64) -> f32 {
        let dt = dt as f32;
        self.intensity = if want > self.intensity {
            (self.intensity + dt / 0.15).min(want)
        } else {
            (self.intensity - dt / 0.8).max(want)
        };
        if self.intensity <= 0.0 {
            if let Some(p) = self.player.take() {
                p.stop.store(true, Relaxed);
            }
            return 1.0;
        }
        if t >= self.next_surge {
            self.next_surge = t + 0.1 + 0.5 * self.random.next() as f64;
            self.surge_target = self.random.next();
        }
        self.surge += (self.surge_target - self.surge) * (dt / 0.08).min(1.0);

        // If there is no way to play sound this simply stays silent, and isn't
        // tried again until the next time.
        let player = self.player.get_or_insert_with(|| {
            let shared = Arc::new(Shared::default());
            let theirs = shared.clone();
            std::thread::spawn(move || unsafe { play(&theirs) });
            shared
        });
        // Squared, because that is closer to how loudness is heard.
        let level = volume * volume * self.intensity * (0.3 + 0.7 * self.surge);
        player.level.store(level.to_bits(), Relaxed);
        1.0 - DIP * self.intensity * self.surge
    }

    pub fn active(&self) -> bool {
        self.intensity > 0.0
    }
}

/// Makes the sound itself: a hiss in the range of a small radio, with crackles.
struct Static {
    random: Random,
    level: f32,
    high: f32,
    low: f32,
    crackle: f32,
}

impl Static {
    fn new() -> Static {
        Static {
            random: Random(0x9E37_79B9),
            level: 0.0,
            high: 0.0,
            low: 0.0,
            crackle: 0.0,
        }
    }

    fn sample(&mut self, level: f32) -> f32 {
        // Smooth enough not to click when the level changes.
        self.level += (level - self.level) * 0.0007;
        let noise = self.random.next() * 2.0 - 1.0;
        self.high += (noise - self.high) * 0.37;
        self.low += (self.high - self.low) * 0.05;
        let hiss = self.high - self.low;
        // About 25 crackles a second, each a few thousandths of a second long.
        if self.random.next() < 25.0 / RATE as f32 {
            self.crackle = 1.0 + 3.0 * self.random.next();
        }
        self.crackle *= 0.994;
        (hiss * (0.5 + self.crackle) * self.level).clamp(-1.0, 1.0)
    }
}

/// Plays until told to stop, then fades out and returns.
unsafe fn play(shared: &Shared) -> Result<()> {
    CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    let result = play_on_default_device(shared);
    CoUninitialize();
    result
}

unsafe fn play_on_default_device(shared: &Shared) -> Result<()> {
    const CHANNELS: u16 = 2;
    const FRAME: u16 = CHANNELS * 4;
    let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let client: IAudioClient = devices
        .GetDefaultAudioEndpoint(eRender, eConsole)?
        .Activate(CLSCTX_ALL, None)?;
    let format = WAVEFORMATEX {
        wFormatTag: 3, // 32-bit float
        nChannels: CHANNELS,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * FRAME as u32,
        nBlockAlign: FRAME,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    // Windows converts to whatever the device uses.
    let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    let tenth_of_a_second = 1_000_000;
    client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        flags,
        tenth_of_a_second,
        0,
        &format,
        None,
    )?;
    let size = client.GetBufferSize()?;
    let output: IAudioRenderClient = client.GetService()?;
    let mut sound = Static::new();
    let mut started = false;
    loop {
        let stopping = shared.stop.load(Relaxed);
        if stopping && sound.level < 1e-5 {
            break;
        }
        let level = if stopping {
            0.0
        } else {
            f32::from_bits(shared.level.load(Relaxed))
        };
        let frames = size - client.GetCurrentPadding()?;
        if frames > 0 {
            let buffer = output.GetBuffer(frames)? as *mut [f32; CHANNELS as usize];
            for i in 0..frames as usize {
                *buffer.add(i) = [sound.sample(level); CHANNELS as usize];
            }
            output.ReleaseBuffer(frames, 0)?;
            shared.played.fetch_add(frames as u64, Relaxed);
        }
        if !started {
            client.Start()?;
            started = true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Let what is already queued play out.
    std::thread::sleep(Duration::from_millis(100));
    client.Stop()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loudness(level: f32) -> (f32, f32) {
        let mut s = Static::new();
        let sound: Vec<f32> = (0..RATE * 4).map(|_| s.sample(level)).collect();
        let sound = &sound[RATE as usize..];
        let rms = (sound.iter().map(|x| x * x).sum::<f32>() / sound.len() as f32).sqrt();
        (rms, sound.iter().fold(0.0, |a, x| a.max(x.abs())))
    }

    #[test]
    fn static_is_silent_at_zero_and_crackles_when_loud() {
        assert_eq!(loudness(0.0), (0.0, 0.0));
        let ((quiet, _), (loud, peak)) = (loudness(0.1), loudness(0.8));
        println!("rms {loud} peak {peak}");
        assert!(quiet > 0.0 && loud > quiet * 5.0);
        assert!(peak <= 1.0);
        // A steady hiss peaks at about 4 times its average.
        assert!(peak / loud > 5.0, "{peak} {loud}");
    }

    /// Volume 0 throughout, so this makes no sound.
    #[test]
    fn music_wavers_and_then_recovers() {
        let mut i = Interference::new();
        let mut run = |want, from: i32, to: i32| -> Vec<f32> {
            (from..to)
                .map(|n| i.step(want, 0.0, n as f64 * 0.05, 0.05))
                .collect()
        };
        let music = run(1.0, 0, 200);
        let low = music.iter().copied().fold(1.0, f32::min);
        let high = music[20..].iter().copied().fold(0.0, f32::max);
        assert!((1.0 - DIP - 0.001..0.6).contains(&low), "{low}");
        assert!(high > low + 0.2, "{high}");
        assert_eq!(run(0.0, 200, 220).last(), Some(&1.0));
        assert!(!i.active() && i.player.is_none());
    }

    /// Needs a sound device; plays at volume 0.
    #[test]
    #[ignore]
    fn windows_plays_it() {
        let mut i = Interference::new();
        i.step(1.0, 0.0, 0.0, 0.05);
        let player = i.player.clone().unwrap();
        std::thread::sleep(Duration::from_millis(1000));
        let played = player.played.load(Relaxed);
        println!("{played} frames in a second");
        assert!((40_000..60_000).contains(&played));
        i.step(0.0, 0.0, 1.0, 10.0);
        std::thread::sleep(Duration::from_millis(500));
        // Only ours is left, so the thread has finished.
        assert_eq!(Arc::strong_count(&player), 1);
    }
}
