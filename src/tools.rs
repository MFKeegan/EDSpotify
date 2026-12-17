//! Command-line helpers for checking and tuning.
use crate::audio::{self, Audio};
use crate::config::{Config, Kind};
use crate::interference::Signal;
use crate::journal;
use crate::logic::{timestamp, Logic};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

/// Run old journals through the logic and report what would have happened.
/// Status.json has no history, so FSD charging is not included.
pub fn replay(path: &Path) {
    const STEP: f64 = 0.5;
    const KINDS: usize = Kind::ALL.len();
    let cfg = Config::parse("");
    let files = if path.is_dir() {
        journal::files(path)
    } else {
        vec![path.to_path_buf()]
    };
    let (mut total, mut bad, mut weak, mut bursts) = (0.0, 0.0, 0.0, 0);
    let (mut ducked, mut count, mut longest) = ([0.0f64; KINDS], [0u32; KINDS], [0.0f64; KINDS]);
    for f in &files {
        let bytes = fs::read(f).unwrap_or_default();
        let mut logic = Logic::default();
        let mut t = None;
        let mut signal = Signal::Clear;
        let mut current: Option<(Kind, f64)> = None;
        for line in String::from_utf8_lossy(&bytes).lines() {
            let Some(ts) = timestamp(line) else { continue };
            let t = t.get_or_insert(ts);
            while *t < ts {
                let kind = logic.active(*t, &cfg);
                if current.map(|c| c.0) != kind {
                    current = kind.map(|k| (k, *t));
                    if let Some(k) = kind {
                        count[k as usize] += 1;
                    }
                }
                if let Some((k, since)) = current {
                    let i = k as usize;
                    ducked[i] += STEP;
                    longest[i] = longest[i].max(*t + STEP - since);
                }
                let before = std::mem::replace(&mut signal, logic.signal(*t, &cfg));
                if signal == Signal::Bad {
                    bad += STEP;
                    bursts += (before != Signal::Bad) as u32;
                } else if signal == Signal::Weak {
                    weak += STEP;
                }
                *t += STEP;
                total += STEP;
            }
            logic.journal_line(line, ts, &cfg);
        }
    }
    println!("{} journals, {:.1} hours", files.len(), total / 3600.0);
    for k in Kind::ALL {
        let i = k as usize;
        println!(
            "{:8} {:5} times  {:6.1} min  longest {:5.0} s",
            k.key(),
            count[i],
            ducked[i] / 60.0,
            longest[i]
        );
    }
    println!(
        "cutouts  {bursts:5} times  {:6.1} min, and {:.1} min in hyperspace",
        bad / 60.0,
        weak / 60.0
    );
    let share = ducked.iter().sum::<f64>() / f64::max(total, 1.0) * 100.0;
    println!("ducked {share:.1}% of the time");
}

/// Print Spotify's level and volume twice a second.
pub fn meter(secs: f64) -> windows::core::Result<()> {
    let mut audio = Audio::new(Default::default())?;
    let start = Instant::now();
    while start.elapsed().as_secs_f64() < secs {
        audio.refresh(&audio::find_programs().0);
        let mut peak = 0.0f32;
        for _ in 0..10 {
            peak = peak.max(audio.spotify_peak());
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("spotify {peak:.3} (volume {:?})", audio.spotify_volume());
    }
    Ok(())
}
