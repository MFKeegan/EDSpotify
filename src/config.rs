use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Jump,
    Combat,
    Alert,
    Docking,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Jump, Kind::Combat, Kind::Alert, Kind::Docking];

    pub fn key(self) -> &'static str {
        match self {
            Kind::Jump => "jump",
            Kind::Combat => "combat",
            Kind::Alert => "alert",
            Kind::Docking => "docking",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Jump => "Jumps",
            Kind::Combat => "Combat",
            Kind::Alert => "Alerts",
            Kind::Docking => "Docking",
        }
    }

    fn parse(s: &str) -> Option<Kind> {
        Kind::ALL
            .into_iter()
            .find(|k| k.key().eq_ignore_ascii_case(s.trim()))
    }
}

pub const DEFAULT: &str = include_str!("default_config.ini");

pub struct Config {
    pub enabled: bool,
    pub mute_game_music: bool,
    pub check_for_updates: bool,
    /// Empty means the usual place.
    pub journal_dir: String,
    pub stopped_after: f64,
    pub fade_down: f64,
    pub fade_up: f64,
    pub release_delay: f64,
    /// Static during interdictions, emergency drops and the like.
    pub static_danger: bool,
    pub static_hyperspace: bool,
    pub static_volume: f32,
    levels: [f32; Kind::ALL.len()],
    kinds_on: [bool; Kind::ALL.len()],
    pub events: HashMap<String, (Kind, f64)>,
}

type Ini = HashMap<(String, String), String>;

impl Config {
    /// Anything missing or unreadable falls back to its default.
    pub fn parse(text: &str) -> Config {
        let defaults = read_ini(DEFAULT);
        let user = read_ini(text);
        let lookup = |ini: &Ini, s: &str, k: &str| ini.get(&(s.into(), k.into())).cloned();
        let num = |s: &str, k: &str, lo: f64, hi: f64| -> f64 {
            [&user, &defaults]
                .into_iter()
                .filter_map(|ini| lookup(ini, s, k)?.parse::<f64>().ok())
                .find(|n| n.is_finite())
                .unwrap_or(lo)
                .clamp(lo, hi)
        };
        let flag = |s: &str, k: &str| {
            let v = lookup(&user, s, k)
                .or_else(|| lookup(&defaults, s, k))
                .unwrap_or_default();
            !matches!(
                v.to_ascii_lowercase().as_str(),
                "no" | "off" | "false" | "0"
            )
        };
        // The file's events go on top of the default ones, so that events added
        // in a newer version also reach people who keep their old file.
        let events = [&defaults, &user]
            .into_iter()
            .flat_map(|ini| ini.iter().filter(|((s, _), _)| s == "events"))
            .map(|((_, name), v)| (name.clone(), parse_event(v)))
            .collect::<HashMap<_, _>>()
            .into_iter()
            .filter_map(|(name, rule)| Some((name, rule?)))
            .collect();
        Config {
            enabled: flag("general", "enabled"),
            mute_game_music: flag("general", "mute_game_music"),
            check_for_updates: flag("general", "check_for_updates"),
            journal_dir: lookup(&user, "general", "journal_dir").unwrap_or_default(),
            stopped_after: num("general", "spotify_stopped_after", 1.0, 600.0),
            fade_down: num("general", "fade_down", 0.01, 30.0),
            fade_up: num("general", "fade_up", 0.01, 30.0),
            release_delay: num("general", "release_delay", 0.0, 60.0),
            static_danger: flag("static", "danger"),
            static_hyperspace: flag("static", "hyperspace"),
            static_volume: num("static", "volume", 0.0, 100.0) as f32 / 100.0,
            levels: Kind::ALL.map(|k| num("levels", k.key(), 0.0, 100.0) as f32 / 100.0),
            kinds_on: Kind::ALL.map(|k| flag("enabled", k.key())),
            events,
        }
    }

    pub fn level(&self, k: Kind) -> f32 {
        self.levels[k as usize]
    }

    pub fn kind_on(&self, k: Kind) -> bool {
        self.kinds_on[k as usize]
    }
}

/// "alert, 5"; anything else, such as "off", means no ducking.
fn parse_event(value: &str) -> Option<(Kind, f64)> {
    let (kind, secs) = value.split_once(',')?;
    let secs = secs.trim().parse::<f64>().ok().filter(|n| n.is_finite())?;
    Some((Kind::parse(kind)?, secs.clamp(0.0, 600.0)))
}

fn section_name(line: &str) -> Option<String> {
    Some(
        line.trim()
            .strip_prefix('[')?
            .strip_suffix(']')?
            .trim()
            .to_ascii_lowercase(),
    )
}

fn read_ini(text: &str) -> Ini {
    let mut out = HashMap::new();
    let mut section = String::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with([';', '#']) {
            continue;
        }
        if let Some(s) = section_name(line) {
            section = s;
        } else if let Some((k, v)) = line.split_once('=') {
            out.insert(
                (section.clone(), k.trim().to_string()),
                v.trim().to_string(),
            );
        }
    }
    out
}

/// Change one value, leaving comments and layout alone.
pub fn set_value(text: &str, section: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let new = format!("{key} = {value}");
    let start = lines
        .iter()
        .position(|l| section_name(l).as_deref() == Some(section));
    if let Some(start) = start {
        let body = start + 1;
        let end = lines[body..]
            .iter()
            .position(|l| section_name(l).is_some())
            .map_or(lines.len(), |n| body + n);
        let existing = lines[body..end]
            .iter()
            .position(|l| l.split_once('=').is_some_and(|(k, _)| k.trim() == key));
        match existing {
            Some(i) => lines[body + i] = new,
            None => lines.insert(body, new),
        }
    } else {
        lines.extend([String::new(), format!("[{section}]"), new]);
    }
    lines.join("\r\n") + "\r\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse() {
        let c = Config::parse("");
        assert!(c.enabled && c.mute_game_music && c.kind_on(Kind::Docking));
        assert_eq!(c.level(Kind::Jump), 0.25);
        assert_eq!(c.events["UnderAttack"], (Kind::Combat, 10.0));
        assert_eq!(c.events.len(), 21);
    }

    #[test]
    fn bad_values_fall_back() {
        let c = Config::parse("[levels]\njump = loud\ncombat = 900\n[general]\nfade_up = NaN");
        assert_eq!(c.level(Kind::Jump), 0.25);
        assert_eq!(c.level(Kind::Combat), 1.0);
        assert_eq!(c.fade_up, 1.5);
    }

    #[test]
    fn events_add_to_the_defaults_and_can_be_turned_off() {
        let c = Config::parse("[events]\nDocked = off\nDied = alert, 3\nMine = jump, 2");
        assert!(!c.events.contains_key("Docked"));
        assert_eq!(c.events["Died"], (Kind::Alert, 3.0));
        assert_eq!(c.events["Mine"], (Kind::Jump, 2.0));
        assert_eq!(c.events["UnderAttack"], (Kind::Combat, 10.0));
    }

    #[test]
    fn settings_from_older_versions_are_ignored() {
        let old = "[levels]\nloud = 50\n[enabled]\nloud = yes\n[loud]\nthreshold_db = 9\n";
        let c = Config::parse(&format!(
            "{old}[events]\nDocked = loud, 3\nDied = combat, 8"
        ));
        assert!(!c.events.contains_key("Docked"));
        assert_eq!(c.level(Kind::Jump), 0.25);
    }

    #[test]
    fn set_value_edits_only_its_section() {
        let t = set_value(DEFAULT, "enabled", "jump", "no");
        let c = Config::parse(&t);
        assert!(!c.kind_on(Kind::Jump));
        assert_eq!(c.level(Kind::Jump), 0.25);
        assert!(t.contains("; Master switch"));
        assert!(!Config::parse(&set_value("", "general", "enabled", "no")).enabled);
    }
}
