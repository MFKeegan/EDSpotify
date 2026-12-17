//! Ties the game, the mixer and the settings together, one tick at a time.
use crate::audio::{self, Audio};
use crate::config::{self, Config, Kind};
use crate::interference::Interference;
use crate::journal::{self, Journal};
use crate::logic::{Fader, Logic};
use crate::{gamemusic, state::State, update::Version};
use std::fs;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const FAST_MS: u32 = 50;
/// With no game running there is nothing to react to quickly.
const IDLE_MS: u32 = 1000;

pub struct App {
    dir: PathBuf,
    pub cfg: Config,
    cfg_time: Option<SystemTime>,
    audio: Audio,
    journal: Journal,
    logic: Logic,
    fader: Fader,
    interference: Interference,
    /// What Spotify's volume is multiplied by right now.
    gain: f32,
    game_running: bool,
    spotify_playing: bool,
    last_sound: f64,
    music_muted: bool,
    /// The (wanted mute, game running) the settings file was last synced for.
    music_synced: Option<(bool, bool)>,
    pub music_error: Option<String>,
    test_until: f64,
    static_test_until: f64,
    last_tick: Instant,
    next_scan: f64,
    next_status: f64,
    reason: Option<Kind>,
    next_update_check: f64,
    /// A newer version, once one has been found.
    pub update: Option<Version>,
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl App {
    pub fn new(dir: PathBuf) -> windows::core::Result<App> {
        let state = State::load(&dir);
        let mut app = App {
            cfg: Config::parse(""),
            cfg_time: None,
            audio: Audio::new(state.volumes)?,
            journal: Journal::new(PathBuf::new()),
            logic: Logic::default(),
            fader: Fader::new(),
            interference: Interference::new(),
            gain: 1.0,
            game_running: false,
            spotify_playing: false,
            last_sound: f64::MIN,
            music_muted: state.music_muted,
            music_synced: None,
            music_error: None,
            test_until: 0.0,
            static_test_until: 0.0,
            last_tick: Instant::now(),
            next_scan: 0.0,
            next_status: 0.0,
            reason: None,
            // Give the network a moment after signing in.
            next_update_check: unix_now() + 30.0,
            update: None,
            dir,
        };
        app.load_config();
        let dir = match app.cfg.journal_dir.as_str() {
            "" => journal::default_dir(),
            custom => PathBuf::from(custom),
        };
        app.journal = Journal::new(dir);
        Ok(app)
    }

    pub fn config_file(&self) -> PathBuf {
        self.dir.join("config.ini")
    }

    pub fn load_config(&mut self) {
        let path = self.config_file();
        let time = fs::metadata(&path).and_then(|m| m.modified()).ok();
        if time != self.cfg_time {
            self.cfg = Config::parse(&fs::read_to_string(&path).unwrap_or_default());
            self.cfg_time = time;
        }
    }

    pub fn change_config(&mut self, section: &str, key: &str, value: &str) {
        let path = self.config_file();
        let text = fs::read_to_string(&path).unwrap_or_else(|_| config::DEFAULT.into());
        let text = config::set_value(&text, section, key, value);
        let _ = fs::write(&path, &text);
        self.cfg = Config::parse(&text);
        self.cfg_time = fs::metadata(&path).and_then(|m| m.modified()).ok();
    }

    /// One step. Returns how many milliseconds to wait until the next one.
    pub fn tick(&mut self) -> u32 {
        let now = unix_now();
        let dt = self.last_tick.elapsed().as_secs_f64().min(0.2);
        self.last_tick = Instant::now();

        if now >= self.next_scan {
            self.next_scan = now + 2.0;
            self.scan();
        }

        // Fully ducked Spotify may read as silent, so don't judge it then.
        if self.audio.spotify_peak() > 0.0005 || (self.spotify_playing && self.gain < 0.05) {
            self.last_sound = now;
        }
        self.spotify_playing = now - self.last_sound < self.cfg.stopped_after;

        self.reason = None;
        let mut bad_signal = 0.0;
        if self.game_running {
            self.journal.poll(&mut self.logic, now, &self.cfg);
            if now >= self.next_status {
                self.next_status = now + 0.25;
                self.journal.poll_status(&mut self.logic, now);
            }
            if self.cfg.enabled {
                self.reason = self.logic.active(now, &self.cfg);
                if self.spotify_playing {
                    bad_signal = self.logic.interference(now, &self.cfg);
                }
            }
        }
        let testing_static = now < self.static_test_until;
        if testing_static {
            bad_signal = 1.0;
        }
        let testing = now < self.test_until;
        let kind = if testing {
            Some(Kind::Jump)
        } else if testing_static {
            Some(Kind::Combat)
        } else {
            self.reason
        };
        let gain = self
            .fader
            .step(kind.map(|k| self.cfg.level(k)), now, dt, &self.cfg);
        let volume = self.cfg.static_volume;
        self.gain = gain * self.interference.step(bad_signal, volume, now, dt);
        self.audio.set_gain(self.gain);

        self.sync_game_music();
        if self.audio.saved_changed {
            self.save_state();
        }
        if self.game_running || testing || self.gain < 1.0 || self.interference.active() {
            FAST_MS
        } else {
            IDLE_MS
        }
    }

    /// The slower checks: settings, which programs run, which journal is newest.
    fn scan(&mut self) {
        self.load_config();
        let (spotify, running) = audio::find_programs();
        self.audio.refresh(&spotify);
        if self.game_running && !running {
            self.logic.reset();
        }
        self.game_running = running;
        if running {
            self.journal.find_newest();
        }
    }

    fn sync_game_music(&mut self) {
        let mute = self.cfg.enabled && self.cfg.mute_game_music && self.spotify_playing;
        // The game can rewrite its settings from memory, so check again whenever
        // it starts or stops as well as when Spotify does.
        let wanted = Some((mute, self.game_running));
        if self.music_synced != wanted {
            self.music_synced = wanted;
            self.set_game_music(mute);
        }
    }

    fn set_game_music(&mut self, mute: bool) {
        let before = self.music_muted;
        let dir = gamemusic::settings_dir();
        self.music_error = gamemusic::sync(&dir, &self.dir, mute, &mut self.music_muted).err();
        if self.music_muted != before {
            self.save_state();
        }
    }

    fn save_state(&mut self) {
        self.audio.saved_changed = false;
        State::save(&self.dir, self.music_muted, &self.audio.saved);
    }

    /// True when it is time for the daily update check.
    pub fn update_due(&mut self) -> bool {
        let now = unix_now();
        let due = self.cfg.check_for_updates && now >= self.next_update_check;
        if due {
            self.next_update_check = now + 24.0 * 3600.0;
        }
        due
    }

    pub fn retry_update_soon(&mut self) {
        self.next_update_check = unix_now() + 3600.0;
    }

    pub fn test(&mut self) {
        self.test_until = unix_now() + 3.0;
    }

    pub fn test_static(&mut self) {
        self.static_test_until = unix_now() + 5.0;
    }

    pub fn ducking(&self) -> bool {
        self.gain < 1.0
    }

    /// Put everything back the way we found it.
    pub fn shut_down(&mut self) {
        self.audio.set_gain(1.0);
        self.set_game_music(false);
        self.save_state();
    }

    pub fn status(&self) -> String {
        if !self.cfg.enabled {
            "Off".into()
        } else if let Some(k) = self.reason {
            format!("Ducking: {}", k.label())
        } else if !self.game_running {
            "Waiting for Elite Dangerous".into()
        } else if !self.spotify_playing {
            "Spotify is not playing".into()
        } else {
            "Listening".into()
        }
    }
}
