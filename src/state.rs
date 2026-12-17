//! The little we must remember across a crash, so nothing stays turned down.
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Default)]
pub struct State {
    pub music_muted: bool,
    pub volumes: HashMap<String, f32>,
}

impl State {
    pub fn load(dir: &Path) -> State {
        let mut s = State::default();
        for line in fs::read_to_string(dir.join("state.txt"))
            .unwrap_or_default()
            .lines()
        {
            let mut parts = line.splitn(3, '\t');
            match (parts.next(), parts.next(), parts.next()) {
                (Some("music_muted"), Some("1"), _) => s.music_muted = true,
                (Some("volume"), Some(v), Some(id)) => {
                    if let Ok(v) = v.parse::<f32>() {
                        s.volumes.insert(id.to_string(), v.clamp(0.0, 1.0));
                    }
                }
                _ => {}
            }
        }
        s
    }

    pub fn save(dir: &Path, music_muted: bool, volumes: &HashMap<String, f32>) {
        let mut out = format!("music_muted\t{}\n", music_muted as u8);
        for (id, v) in volumes {
            out += &format!("volume\t{v}\t{id}\n");
        }
        let _ = fs::write(dir.join("state.txt"), out);
    }
}
