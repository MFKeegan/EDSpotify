//! Flips the music mute in Elite's audio settings file.
use std::fs;
use std::path::{Path, PathBuf};

pub const BACKUP: &str = "elite-audio-settings.backup";

pub fn settings_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("Frontier Developments\\Elite Dangerous\\Options\\Audio")
}

/// The most recently written custom preset, which is the one in use.
fn settings_file(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            n.starts_with("custom.") && n.ends_with(".audio")
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

/// Byte position of the 0 or 1 in `<MusicVolume ... Muted="0" />`.
fn muted_at(text: &str) -> Option<usize> {
    let start = text.find("<MusicVolume ")?;
    let end = start + text[start..].find('>')?;
    let pos = start + text[start..end].find("Muted=\"")? + 7;
    matches!(text.get(pos..pos + 2)?, "0\"" | "1\"").then_some(pos)
}

/// Make the file match `mute`. `ours` remembers whether the current mute is one
/// we made, so a mute the player chose is never undone.
pub fn sync(dir: &Path, backup_dir: &Path, mute: bool, ours: &mut bool) -> Result<(), String> {
    if !mute && !*ours {
        return Ok(());
    }
    let err = |e: std::io::Error| e.to_string();
    let path = settings_file(dir).ok_or("no custom audio settings file")?;
    let mut text = fs::read_to_string(&path).map_err(err)?;
    let pos = muted_at(&text).ok_or("no music mute setting found")?;
    let muted = text[pos..].starts_with('1');
    if muted != mute {
        let backup = backup_dir.join(BACKUP);
        if !backup.exists() {
            fs::copy(&path, &backup).map_err(err)?;
        }
        text.replace_range(pos..pos + 1, if mute { "1" } else { "0" });
        // Write beside it and swap, so the game never sees half a file.
        let temp = path.with_extension("edspotify-tmp");
        fs::write(&temp, &text).map_err(err)?;
        fs::rename(&temp, &path).map_err(|e| {
            let _ = fs::remove_file(&temp);
            e.to_string()
        })?;
        *ours = mute;
    } else if !mute {
        *ours = false;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "<Root>\r\n\t<SoundEffectsVolume Value=\"76.9\" Muted=\"0\" />\r\n\t<MusicVolume Value=\"76.4\" Muted=\"0\" />\r\n</Root>";

    fn setup(name: &str, content: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("edspotify-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("Custom.4.5.audio"), content).unwrap();
        d
    }

    #[test]
    fn mutes_and_restores_exactly() {
        let d = setup("a", FILE);
        let read = || fs::read_to_string(d.join("Custom.4.5.audio")).unwrap();
        let mut ours = false;
        sync(&d, &d, true, &mut ours).unwrap();
        assert!(ours && read().contains("<MusicVolume Value=\"76.4\" Muted=\"1\" />"));
        assert!(read().contains("<SoundEffectsVolume Value=\"76.9\" Muted=\"0\" />"));
        sync(&d, &d, false, &mut ours).unwrap();
        assert!(!ours);
        assert_eq!(read(), FILE);
        assert_eq!(fs::read_to_string(d.join(BACKUP)).unwrap(), FILE);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn leaves_the_players_own_mute_alone() {
        let muted = FILE.replace("76.4\" Muted=\"0", "76.4\" Muted=\"1");
        let d = setup("b", &muted);
        let mut ours = false;
        sync(&d, &d, true, &mut ours).unwrap();
        sync(&d, &d, false, &mut ours).unwrap();
        assert_eq!(
            fs::read_to_string(d.join("Custom.4.5.audio")).unwrap(),
            muted
        );
        fs::remove_dir_all(&d).unwrap();
    }
}
