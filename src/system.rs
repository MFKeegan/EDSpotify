//! Starting with Windows, and the helpers the installer calls.
use crate::{audio, gamemusic, known_folder, state::State, wide, CLASS, MUTEX};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::core::{w, Interface, Result, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, LPARAM, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The installer's "Start with Windows" option creates this same shortcut.
fn startup_link() -> Option<PathBuf> {
    Some(known_folder(&FOLDERID_Startup)?.join("EDSpotify.lnk"))
}

pub fn starts_with_windows() -> bool {
    startup_link().is_some_and(|l| l.exists())
}

pub fn set_start_with_windows(on: bool) {
    let (Some(link), Ok(exe)) = (startup_link(), std::env::current_exe()) else {
        return;
    };
    if on {
        let _ = create_link(&link, &exe);
    } else {
        let _ = fs::remove_file(link);
    }
}

fn create_link(link: &Path, exe: &Path) -> Result<()> {
    let exe_w = wide(&exe.to_string_lossy());
    let dir_w = wide(&exe.parent().unwrap_or(exe).to_string_lossy());
    let link_w = wide(&link.to_string_lossy());
    unsafe {
        let s: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        s.SetPath(PCWSTR(exe_w.as_ptr()))?;
        s.SetWorkingDirectory(PCWSTR(dir_w.as_ptr()))?;
        s.SetDescription(w!("Ducks Spotify while things happen in Elite Dangerous"))?;
        s.cast::<IPersistFile>()?
            .Save(PCWSTR(link_w.as_ptr()), true)
    }
}

/// Ask a running copy to quit, which also puts the volumes back, and wait until
/// its process is gone so that its files can be replaced.
pub fn quit_running() {
    for _ in 0..50 {
        unsafe {
            // The mutex lives exactly as long as the process.
            let Ok(mutex) = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, MUTEX) else {
                return;
            };
            let _ = CloseHandle(mutex);
            if let Ok(h) = FindWindowW(CLASS, None) {
                let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Undo anything a crashed copy left behind. Run just before uninstalling.
pub fn clean_up(dir: &Path) {
    quit_running();
    let mut state = State::load(dir);
    let _ = gamemusic::sync(
        &gamemusic::settings_dir(),
        dir,
        false,
        &mut state.music_muted,
    );
    if !state.volumes.is_empty() {
        // Finding a session again is what restores its saved volume.
        if let Ok(mut a) = audio::Audio::new(state.volumes) {
            let (spotify, game) = audio::pids();
            a.refresh(&spotify, &game);
        }
    }
}
