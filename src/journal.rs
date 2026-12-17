//! Follows Elite's newest journal file and Status.json.
use crate::config::Config;
use crate::known_folder;
use crate::logic::{timestamp, Logic, Status};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use windows::Win32::UI::Shell::FOLDERID_SavedGames;

pub struct Journal {
    dir: PathBuf,
    current: Option<(PathBuf, File)>,
    partial: Vec<u8>,
    status_time: Option<SystemTime>,
}

pub fn default_dir() -> PathBuf {
    known_folder(&FOLDERID_SavedGames)
        .unwrap_or_default()
        .join("Frontier Developments\\Elite Dangerous")
}

/// All journals, oldest first. Sorted by time because the naming scheme changed
/// over the years and no longer sorts by itself.
pub fn files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return vec![];
    };
    let mut v: Vec<_> = entries
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("Journal.") && n.ends_with(".log")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    v.sort();
    v.into_iter().map(|(_, p)| p).collect()
}

impl Journal {
    pub fn new(dir: PathBuf) -> Journal {
        Journal {
            dir,
            current: None,
            partial: vec![],
            status_time: None,
        }
    }

    /// Switch to a newer journal if the game has started one.
    pub fn find_newest(&mut self) {
        let Some(path) = files(&self.dir).pop() else {
            return;
        };
        if self.current.as_ref().is_some_and(|(p, _)| *p == path) {
            return;
        }
        if let Ok(f) = File::open(&path) {
            self.current = Some((path, f));
            self.partial.clear();
        }
    }

    pub fn poll(&mut self, logic: &mut Logic, now: f64, cfg: &Config) {
        let Some((_, file)) = &mut self.current else {
            return;
        };
        let before = self.partial.len();
        let _ = file.read_to_end(&mut self.partial);
        if self.partial.len() == before {
            return;
        }
        let Some(end) = self.partial.iter().rposition(|&b| b == b'\n') else {
            return;
        };
        let text = String::from_utf8_lossy(&self.partial[..end]).into_owned();
        self.partial.drain(..=end);
        for line in text.lines() {
            // Timestamps only have whole seconds, so use the clock for fresh
            // lines. Old ones are replayed at their own time to rebuild state.
            let ts = timestamp(line).unwrap_or(now);
            let t = if now - ts < 3.0 { now } else { ts };
            logic.journal_line(line, t, cfg);
        }
    }

    pub fn poll_status(&mut self, logic: &mut Logic, now: f64) {
        let path = self.dir.join("Status.json");
        let modified = fs::metadata(&path).and_then(|m| m.modified()).ok();
        if modified.is_none() || modified == self.status_time {
            return;
        }
        // The game can be halfway through a write; if so, the next poll retries.
        let Ok(text) = fs::read_to_string(&path) else {
            return;
        };
        if !text.trim_end().ends_with('}') {
            return;
        }
        self.status_time = modified;
        logic.set_status(Status::parse(&text), now);
    }
}
