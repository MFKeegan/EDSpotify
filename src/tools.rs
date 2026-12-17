//! Command-line helpers for checking and tuning.
use crate::audio::{self, Audio};
use crate::config::{Config, Kind};
use crate::journal;
use crate::logic::{timestamp, Logic, LoudDetector};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

/// Run old journals through the logic and report what would have happened.
/// Status.json has no history, so FSD charging is not included.
pub fn replay(path: &Path) {
    const STEP: f64 = 0.5;
    let cfg = Config::parse("");
    let files = if path.is_dir() {
        journal::files(path)
    } else {
        vec![path.to_path_buf()]
    };
    let mut total = 0.0;
    let (mut ducked, mut count, mut longest) = ([0.0f64; 5], [0u32; 5], [0.0f64; 5]);
    for f in &files {
        let bytes = fs::read(f).unwrap_or_default();
        let mut logic = Logic::default();
        let mut t = None;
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
    let share = ducked.iter().sum::<f64>() / f64::max(total, 1.0) * 100.0;
    println!("ducked {share:.1}% of the time");
}

/// Print both programs' levels twice a second.
pub fn meter(secs: f64) -> windows::core::Result<()> {
    let mut audio = Audio::new(Default::default())?;
    let cfg = Config::parse("");
    let mut loud = LoudDetector::default();
    let start = Instant::now();
    let (mut spotify, mut game, mut hits) = (0.0f32, 0.0f32, 0);
    for i in 1.. {
        if start.elapsed().as_secs_f64() > secs {
            break;
        }
        if i % 40 == 1 {
            let (a, b) = audio::pids();
            audio.refresh(&a, &b);
        }
        spotify = spotify.max(audio.spotify_peak());
        let peak = audio.game_peak();
        game = game.max(peak);
        hits += loud.update(peak, 0.05, cfg.threshold_db, cfg.floor_db) as u32;
        if i % 10 == 0 {
            println!(
                "{:6.1}s  spotify {spotify:.3} (volume {:?})  game {game:.3}  loud {hits}/10",
                start.elapsed().as_secs_f64(),
                audio.spotify_volume()
            );
            (spotify, game, hits) = (0.0, 0.0, 0);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
