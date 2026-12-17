//! Decides, from game events alone, whether Spotify should be ducked.
//! Knows nothing about Windows; every input carries a time in seconds.
use crate::config::{Config, Kind};

const FLAG_FSD_CHARGING: u64 = 1 << 17;
const FLAG_INTERDICTED: u64 = 1 << 23;
const FLAG_FSD_JUMP: u64 = 1 << 30;
/// Longest a jump may last if its arrival event never shows up.
const JUMP_TIMEOUT: f64 = 90.0;

#[derive(Default)]
pub struct Logic {
    jump_until: f64,
    combat_music: bool,
    holds: [f64; 5],
    flags: u64,
}

impl Logic {
    pub fn reset(&mut self) {
        *self = Logic::default();
    }

    pub fn set_flags(&mut self, flags: u64) {
        self.flags = flags;
    }

    pub fn journal_line(&mut self, line: &str, t: f64, cfg: &Config) {
        let Some(event) = field(line, "event") else {
            return;
        };
        match event {
            "StartJump" => self.jump_until = t + JUMP_TIMEOUT,
            "FSDJump" => self.jump_until = t + 4.0,
            "SupercruiseEntry" => self.jump_until = t + 2.0,
            // Dropping out cancels any jump still marked as running.
            "SupercruiseExit" => self.jump_until = t,
            "Music" => {
                let track = field(line, "MusicTrack").unwrap_or("");
                let fighting = track.starts_with("Combat") || track == "Interdiction";
                if self.combat_music && !fighting {
                    self.hold(Kind::Combat, t + 4.0);
                }
                self.combat_music = fighting;
                if track == "MainMenu" {
                    self.reset();
                }
            }
            "Shutdown" | "Fileheader" | "LoadGame" => self.reset(),
            _ => {}
        }
        if let Some(&(kind, secs)) = cfg.events.get(event) {
            self.hold(kind, t + secs);
        }
    }

    pub fn hold(&mut self, kind: Kind, until: f64) {
        let h = &mut self.holds[kind as usize];
        *h = h.max(until);
    }

    fn is_active(&self, kind: Kind, t: f64) -> bool {
        let sustained = match kind {
            Kind::Jump => {
                t < self.jump_until || self.flags & (FLAG_FSD_CHARGING | FLAG_FSD_JUMP) != 0
            }
            Kind::Combat => self.combat_music || self.flags & FLAG_INTERDICTED != 0,
            _ => false,
        };
        sustained || t < self.holds[kind as usize]
    }

    /// The active kind with the lowest volume, if any.
    pub fn active(&self, t: f64, cfg: &Config) -> Option<Kind> {
        Kind::ALL
            .into_iter()
            .filter(|&k| cfg.kind_on(k) && self.is_active(k, t))
            .min_by(|&a, &b| cfg.level(a).total_cmp(&cfg.level(b)))
    }
}

/// Spots the game suddenly getting louder than it has been lately.
#[derive(Default)]
pub struct LoudDetector {
    fast: f32,
    slow: f32,
    age: f32,
}

impl LoudDetector {
    pub fn update(&mut self, peak: f32, dt: f32, threshold_db: f32, floor_db: f32) -> bool {
        let db = 20.0 * peak.max(1e-4).log10();
        // The average never sinks far below the floor, so ordinary ambience
        // after a silence is not a cue.
        let average_input = db.max(floor_db - threshold_db);
        if self.age == 0.0 {
            self.fast = db;
            self.slow = average_input;
        }
        self.age += dt;
        let ease = |tau: f32| 1.0 - (-dt / tau).exp();
        self.fast += (db - self.fast) * ease(0.15);
        self.slow += (average_input - self.slow) * ease(10.0);
        self.age > 5.0 && self.fast > floor_db && self.fast > self.slow + threshold_db
    }
}

/// Moves the Spotify gain towards its target.
pub struct Fader {
    pub gain: f32,
    release_at: f64,
    held: f32,
}

impl Fader {
    pub fn new() -> Fader {
        Fader {
            gain: 1.0,
            release_at: 0.0,
            held: 1.0,
        }
    }

    pub fn step(&mut self, want: Option<f32>, t: f64, dt: f64, cfg: &Config) -> f32 {
        let target = match want {
            Some(level) => {
                self.release_at = t + cfg.release_delay;
                self.held = level;
                level
            }
            None if t < self.release_at => self.held,
            None => 1.0,
        };
        self.gain = if target < self.gain {
            (self.gain - (dt / cfg.fade_down) as f32).max(target)
        } else {
            (self.gain + (dt / cfg.fade_up) as f32).min(target)
        };
        self.gain
    }
}

/// Read a string field from one journal line. The journal is flat enough that a
/// full JSON parser would be dead weight; quotes inside chat text are escaped,
/// so they can't look like a key.
pub fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\":\"");
    let rest = &line[line.find(&pat)? + pat.len()..];
    rest.split('"').next()
}

pub fn number(text: &str, key: &str) -> Option<u64> {
    let pat = format!("\"{key}\":");
    let rest = text[text.find(&pat)? + pat.len()..].trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// "2026-12-17T15:23:05Z" to Unix seconds.
pub fn timestamp(line: &str) -> Option<f64> {
    let s = field(line, "timestamp")?;
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    // Days since 1970, counting years from March so leap days come last.
    let y = if m <= 2 { y - 1 } else { y };
    let day_of_year = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = y * 365 + y / 4 - y / 100 + y / 400 + day_of_year - 719468;
    Some((days * 86400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lines: &[(&str, f64)]) -> (Logic, Config) {
        let cfg = Config::parse("");
        let mut l = Logic::default();
        for (s, t) in lines {
            l.journal_line(s, *t, &cfg);
        }
        (l, cfg)
    }

    #[test]
    fn jump_lasts_until_arrival() {
        let start = r#"{ "event":"StartJump", "JumpType":"Hyperspace" }"#;
        let (l, c) = run(&[(start, 100.0)]);
        assert_eq!(l.active(118.0, &c), Some(Kind::Jump));
        assert_eq!(l.active(191.0, &c), None);
        let (l, c) = run(&[(start, 100.0), (r#"{ "event":"FSDJump" }"#, 118.0)]);
        assert_eq!(l.active(121.0, &c), Some(Kind::Jump));
        assert_eq!(l.active(123.0, &c), None);
    }

    #[test]
    fn combat_follows_music() {
        let a = r#"{ "event":"Music", "MusicTrack":"Combat_Dogfight" }"#;
        let b = r#"{ "event":"Music", "MusicTrack":"Exploration" }"#;
        let (l, c) = run(&[(a, 10.0)]);
        assert_eq!(l.active(500.0, &c), Some(Kind::Combat));
        let (l, c) = run(&[(a, 10.0), (b, 60.0)]);
        assert_eq!(l.active(63.0, &c), Some(Kind::Combat));
        assert_eq!(l.active(65.0, &c), None);
    }

    #[test]
    fn lowest_level_wins_and_shutdown_clears() {
        let (mut l, c) = run(&[(r#"{ "event":"HullDamage" }"#, 0.0)]);
        assert_eq!(l.active(1.0, &c), Some(Kind::Alert));
        l.set_flags(FLAG_FSD_CHARGING);
        assert_eq!(l.active(1.0, &c), Some(Kind::Jump));
        l.journal_line(r#"{ "event":"Shutdown" }"#, 1.0, &c);
        assert_eq!(l.active(1.0, &c), None);
    }

    #[test]
    fn chat_cannot_fake_an_event() {
        let line = r#"{ "event":"ReceiveText", "Message":"\"event\":\"UnderAttack\"" }"#;
        let (l, c) = run(&[(line, 0.0)]);
        assert_eq!(l.active(1.0, &c), None);
    }

    #[test]
    fn parses_timestamps_and_flags() {
        let ts = |s: &str| timestamp(&format!(r#"{{ "timestamp":"{s}" }}"#));
        assert_eq!(ts("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(ts("2000-03-01T00:00:00Z"), Some(951868800.0));
        assert_eq!(ts("2024-02-29T12:00:00Z"), Some(1709208000.0));
        assert_eq!(
            number(r#"{ "Flags":150994968, "Flags2":1 }"#, "Flags"),
            Some(150994968)
        );
    }

    #[test]
    fn fades_down_fast_and_back_to_full() {
        let c = Config::parse("");
        let mut f = Fader::new();
        for i in 0..10 {
            f.step(Some(0.25), i as f64 * 0.05, 0.05, &c);
        }
        assert_eq!(f.gain, 0.25);
        assert_eq!(f.step(None, 0.6, 0.05, &c), 0.25); // release delay
        for i in 0..60 {
            f.step(None, 2.0 + i as f64 * 0.05, 0.05, &c);
        }
        assert_eq!(f.gain, 1.0);
    }

    #[test]
    fn loud_detector_fires_on_a_jump_in_level_then_adapts() {
        let mut d = LoudDetector::default();
        let mut feed = |peak: f32, secs: f32| {
            let n = (secs / 0.05) as usize;
            (0..n).filter(|_| d.update(peak, 0.05, 9.0, -32.0)).count()
        };
        assert_eq!(feed(0.05, 30.0), 0);
        assert!(feed(0.5, 1.0) > 10);
        feed(0.5, 60.0);
        assert_eq!(feed(0.5, 5.0), 0);
    }
}
