//! Decides, from game events alone, whether Spotify should be ducked.
//! Knows nothing about Windows; every input carries a time in seconds.
use crate::config::{Config, Kind};
use crate::interference::Signal;

const FLAG_SHIELDS_UP: u64 = 1 << 3;
const FLAG_LOW_FUEL: u64 = 1 << 19;
const FLAG_OVERHEATING: u64 = 1 << 20;
const FLAG_IN_DANGER: u64 = 1 << 22;
const FLAG_IN_SRV: u64 = 1 << 26;
/// Main ship, fighter or SRV; all clear on foot.
const FLAGS_VEHICLE: u64 = 7 << 24;
const FLAG2_ON_FOOT: u64 = 1;
/// Low oxygen, low health, cold, hot, very cold, very hot.
const FLAGS2_SUIT_WARNINGS: u64 = 0b111111 << 6;
/// How long to stay ducked for an alert seen in Status.json.
const STATUS_ALERT: f64 = 5.0;
/// Combat music shorter than this is a blip, such as when boarding an SRV.
const MUSIC_BLIP: f64 = 1.5;
const FLAG_FSD_CHARGING: u64 = 1 << 17;
const FLAG_INTERDICTED: u64 = 1 << 23;
const FLAG_FSD_JUMP: u64 = 1 << 30;
/// From the StartJump event until the ship is in the tunnel.
const JUMP_COUNTDOWN: f64 = 5.0;
/// Longest a jump may last if its arrival event never shows up.
const JUMP_TIMEOUT: f64 = 90.0;

/// The parts of Status.json that matter here.
#[derive(Default, Clone, PartialEq)]
pub struct Status {
    flags: u64,
    flags2: u64,
    /// Only reported on foot.
    health: Option<f64>,
    legal: String,
}

impl Status {
    pub fn parse(text: &str) -> Status {
        Status {
            flags: number(text, "Flags").unwrap_or(0),
            flags2: number(text, "Flags2").unwrap_or(0),
            health: number(text, "Health"),
            legal: field(text, "LegalState").unwrap_or_default().to_string(),
        }
    }

    fn on_surface(&self) -> bool {
        self.flags & FLAG_IN_SRV != 0 || self.flags2 & FLAG2_ON_FOOT != 0
    }

    /// Whether something went wrong since `before`. The journal covers the
    /// ship, but says next to nothing in an SRV or on foot.
    fn new_alert(&self, before: &Status) -> bool {
        let place = |s: &Status| (s.flags & FLAGS_VEHICLE, s.flags2 & FLAG2_ON_FOOT);
        if !self.on_surface() || place(self) != place(before) {
            return false;
        }
        let started = self.flags & !before.flags & (FLAG_LOW_FUEL | FLAG_OVERHEATING) != 0
            || self.flags2 & !before.flags2 & FLAGS2_SUIT_WARNINGS != 0;
        let shields = (self.flags ^ before.flags) & FLAG_SHIELDS_UP != 0;
        let hurt = matches!((self.health, before.health), (Some(a), Some(b)) if a < b);
        let crime = self.legal != before.legal && !matches!(self.legal.as_str(), "" | "Clean");
        started || shields || hurt || crime
    }
}

#[derive(Default)]
pub struct Logic {
    jump_until: f64,
    /// When combat music started, while it plays.
    combat_music: Option<f64>,
    holds: [f64; Kind::ALL.len()],
    status: Option<Status>,
    /// The signal stays bad until then, after something violent.
    bad_signal_until: f64,
    /// When the ship enters the tunnel.
    hyperspace: Option<f64>,
    /// When the ship last dropped at its chosen destination, came close to a
    /// planet, and was interdicted.
    arrived: Option<f64>,
    approached: Option<f64>,
    interdicted: Option<f64>,
}

impl Logic {
    pub fn reset(&mut self) {
        *self = Logic::default();
    }

    pub fn set_status(&mut self, status: Status, t: f64) {
        if self.status.as_ref().is_some_and(|s| status.new_alert(s)) {
            self.hold(Kind::Alert, t + STATUS_ALERT);
        }
        self.status = Some(status);
    }

    pub fn journal_line(&mut self, line: &str, t: f64, cfg: &Config) {
        let Some(event) = field(line, "event") else {
            return;
        };
        self.track_signal(event, line, t);
        match event {
            "StartJump" => self.jump_until = t + JUMP_TIMEOUT,
            "FSDJump" => self.jump_until = t + 4.0,
            "SupercruiseEntry" => self.jump_until = t + 2.0,
            // Dropping out cancels any jump still marked as running.
            "SupercruiseExit" => self.jump_until = t,
            "Music" => {
                let track = field(line, "MusicTrack").unwrap_or("");
                let fighting = track.starts_with("Combat") || track == "Interdiction";
                match self.combat_music {
                    Some(start) if !fighting => {
                        if t - start >= MUSIC_BLIP {
                            self.hold(Kind::Combat, t + 4.0);
                        }
                        self.combat_music = None;
                    }
                    None if fighting => self.combat_music = Some(t),
                    _ => {}
                }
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

    fn track_signal(&mut self, event: &str, line: &str, t: f64) {
        let recent = |when: Option<f64>, secs: f64| when.is_some_and(|w| t - w <= secs);
        let mut add = |secs: f64| self.bad_signal_until = self.bad_signal_until.max(t + secs);
        match event {
            "Interdicted" => {
                self.interdicted = Some(t);
                add(6.0);
            }
            "EscapeInterdiction" => self.bad_signal_until = t,
            "JetConeDamage" => add(3.0),
            "CockpitBreached" => add(5.0),
            "SystemsShutdown" => add(8.0),
            "SupercruiseDestinationDrop" => self.arrived = Some(t),
            "ApproachBody" => self.approached = Some(t),
            "SupercruiseExit" => {
                // Elite doesn't say that a drop was an emergency. One in open
                // space without a destination was, and so was one on reaching a
                // planet; gliding down starts well after that.
                let emergency = match field(line, "BodyType") {
                    Some("Station" | "PlanetaryRing") => false,
                    Some("Planet") => recent(self.approached, 3.0),
                    _ => true,
                };
                if emergency && !recent(self.arrived, 10.0) && !recent(self.interdicted, 10.0) {
                    add(5.0);
                }
            }
            _ => {}
        }
        match event {
            "StartJump" if field(line, "JumpType") == Some("Hyperspace") => {
                self.hyperspace = Some(t + JUMP_COUNTDOWN);
            }
            "StartJump" | "FSDJump" | "SupercruiseExit" => self.hyperspace = None,
            _ => {}
        }
    }

    pub fn signal(&self, t: f64, cfg: &Config) -> Signal {
        let caught = self
            .status
            .as_ref()
            .is_some_and(|s| s.flags & FLAG_INTERDICTED != 0);
        let in_tunnel = self
            .hyperspace
            .is_some_and(|start| (start..start + JUMP_TIMEOUT).contains(&t));
        if cfg.cut_danger && (caught || t < self.bad_signal_until) {
            Signal::Bad
        } else if cfg.cut_hyperspace && in_tunnel {
            Signal::Weak
        } else {
            Signal::Clear
        }
    }

    fn hold(&mut self, kind: Kind, until: f64) {
        let h = &mut self.holds[kind as usize];
        *h = h.max(until);
    }

    fn is_active(&self, kind: Kind, t: f64) -> bool {
        let flags = self.status.as_ref().map_or(0, |s| s.flags);
        let on_surface = self.status.as_ref().is_some_and(Status::on_surface);
        let sustained = match kind {
            Kind::Jump => t < self.jump_until || flags & (FLAG_FSD_CHARGING | FLAG_FSD_JUMP) != 0,
            Kind::Combat => {
                self.combat_music
                    .is_some_and(|start| t >= start + MUSIC_BLIP)
                    || flags & FLAG_INTERDICTED != 0
                    || (on_surface && flags & FLAG_IN_DANGER != 0)
            }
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

pub fn number<T: std::str::FromStr>(text: &str, key: &str) -> Option<T> {
    let pat = format!("\"{key}\":");
    let rest = text[text.find(&pat)? + pat.len()..].trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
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
        l.set_status(status(FLAG_FSD_CHARGING, 0, 1.0, "Clean"), 1.0);
        assert_eq!(l.active(1.0, &c), Some(Kind::Jump));
        l.journal_line(r#"{ "event":"Shutdown" }"#, 1.0, &c);
        assert_eq!(l.active(1.0, &c), None);
    }

    fn status(flags: u64, flags2: u64, health: f64, legal: &str) -> Status {
        Status::parse(&format!(
            r#"{{ "event":"Status", "Flags":{flags}, "Flags2":{flags2}, "Oxygen":1.000000, "Health":{health:.6}, "LegalState":"{legal}" }}"#
        ))
    }

    /// What is active just after going from one status to another.
    fn after(before: Status, now: Status) -> Option<Kind> {
        let (mut l, c) = run(&[]);
        l.set_status(before, 10.0);
        assert_eq!(l.active(10.0, &c), None);
        l.set_status(now, 11.0);
        l.active(11.1, &c)
    }

    #[test]
    fn suit_alerts_duck_on_foot() {
        let calm = || status(0, 1, 1.0, "Clean");
        assert_eq!(after(calm(), calm()), None);
        for bit in 6..=11 {
            let warned = status(0, 1 | 1 << bit, 1.0, "Clean");
            assert_eq!(after(calm(), warned.clone()), Some(Kind::Alert), "{bit}");
            assert_eq!(after(warned, calm()), None, "{bit} ending");
        }
        assert_eq!(after(calm(), status(0, 1, 0.8, "Clean")), Some(Kind::Alert));
        assert_eq!(after(status(0, 1, 0.8, "Clean"), calm()), None);
        assert_eq!(
            after(calm(), status(0, 1, 1.0, "Wanted")),
            Some(Kind::Alert)
        );
        assert_eq!(after(calm(), status(8, 1, 1.0, "Clean")), Some(Kind::Alert));
        assert_eq!(
            after(calm(), status(FLAG_IN_DANGER, 1, 1.0, "Clean")),
            Some(Kind::Combat)
        );
    }

    #[test]
    fn srv_alerts_duck() {
        let srv = |extra: u64| status(FLAG_IN_SRV | extra, 0, 1.0, "Clean");
        for flag in [FLAG_LOW_FUEL, FLAG_OVERHEATING, FLAG_SHIELDS_UP] {
            assert_eq!(after(srv(0), srv(flag)), Some(Kind::Alert));
        }
        assert_eq!(after(srv(0), srv(FLAG_IN_DANGER)), Some(Kind::Combat));
    }

    #[test]
    fn changing_vehicle_or_flying_is_not_a_surface_alert() {
        let (ship, srv) = (1 << 24, FLAG_IN_SRV);
        let s = |flags, flags2| status(flags, flags2, 1.0, "Clean");
        assert_eq!(after(s(srv | FLAG_SHIELDS_UP, 0), s(0, 1)), None);
        assert_eq!(after(s(0, 1), s(ship | FLAG_SHIELDS_UP, 0)), None);
        assert_eq!(
            after(s(ship, 0), s(ship | FLAG_LOW_FUEL | FLAG_IN_DANGER, 0)),
            None
        );
    }

    #[test]
    fn a_blip_of_combat_music_is_ignored() {
        let a = r#"{ "event":"Music", "MusicTrack":"Combat_SRV" }"#;
        let b = r#"{ "event":"Music", "MusicTrack":"NoTrack" }"#;
        let (l, c) = run(&[(a, 10.0), (b, 11.0)]);
        assert_eq!(l.active(11.1, &c), None);
    }

    fn signal(lines: &[(&str, f64)], t: f64) -> Signal {
        let (l, c) = run(lines);
        l.signal(t, &c)
    }

    #[test]
    fn interdictions_cut_the_music() {
        let (mut l, c) = run(&[]);
        assert_eq!(l.signal(10.0, &c), Signal::Clear);
        l.set_status(status(FLAG_INTERDICTED, 0, 1.0, "Clean"), 10.0);
        assert_eq!(l.signal(60.0, &c), Signal::Bad);
        l.set_status(status(0, 0, 1.0, "Clean"), 61.0);
        assert_eq!(l.signal(61.0, &c), Signal::Clear);
        let caught = (r#"{ "event":"Interdicted" }"#, 10.0);
        assert_eq!(signal(&[caught], 15.0), Signal::Bad);
        let escaped = (r#"{ "event":"EscapeInterdiction" }"#, 12.0);
        assert_eq!(signal(&[caught, escaped], 12.1), Signal::Clear);
    }

    #[test]
    fn only_emergency_drops_cut_the_music() {
        let exit = |body: &str| format!(r#"{{ "event":"SupercruiseExit", "BodyType":"{body}" }}"#);
        let (star, planet) = (exit("Star"), exit("Planet"));
        let arrive = r#"{ "event":"SupercruiseDestinationDrop" }"#;
        let approach = r#"{ "event":"ApproachBody" }"#;
        assert_eq!(signal(&[(&star, 10.0)], 11.0), Signal::Bad);
        assert_eq!(signal(&[(&star, 10.0)], 16.0), Signal::Clear);
        assert_eq!(signal(&[(arrive, 8.0), (&star, 10.0)], 11.0), Signal::Clear);
        assert_eq!(signal(&[(&exit("Station"), 10.0)], 11.0), Signal::Clear);
        assert_eq!(
            signal(&[(&exit("PlanetaryRing"), 10.0)], 11.0),
            Signal::Clear
        );
        assert_eq!(
            signal(&[(approach, 9.0), (&planet, 10.0)], 11.0),
            Signal::Bad
        );
        // Landing: the glide starts a while after coming close.
        assert_eq!(
            signal(&[(approach, 9.0), (&planet, 33.0)], 34.0),
            Signal::Clear
        );
    }

    #[test]
    fn hyperspace_cuts_a_little() {
        let start = (r#"{ "event":"StartJump", "JumpType":"Hyperspace" }"#, 10.0);
        assert_eq!(signal(&[start], 14.0), Signal::Clear);
        assert_eq!(signal(&[start], 16.0), Signal::Weak);
        let end = (r#"{ "event":"FSDJump" }"#, 28.0);
        assert_eq!(signal(&[start, end], 28.1), Signal::Clear);
        let supercruise = r#"{ "event":"StartJump", "JumpType":"Supercruise" }"#;
        assert_eq!(signal(&[(supercruise, 10.0)], 16.0), Signal::Clear);
    }

    #[test]
    fn cutting_can_be_turned_off() {
        let off = Config::parse("[cutouts]\ndanger = no\nhyperspace = no");
        let (l, _) = run(&[(r#"{ "event":"Interdicted" }"#, 10.0)]);
        assert_eq!(l.signal(11.0, &off), Signal::Clear);
        let jump = r#"{ "event":"StartJump", "JumpType":"Hyperspace" }"#;
        assert_eq!(run(&[(jump, 10.0)]).0.signal(16.0, &off), Signal::Clear);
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
            Some(150994968u64)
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
}
