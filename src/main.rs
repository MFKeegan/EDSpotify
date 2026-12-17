#![windows_subsystem = "windows"]

mod app;
mod audio;
mod config;
mod gamemusic;
mod interference;
mod journal;
mod logic;
mod settings;
mod state;
mod system;
mod tools;
mod tray;
mod update;

use std::path::{Path, PathBuf};
use windows::core::{w, GUID, PCWSTR};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
use windows::Win32::UI::WindowsAndMessaging::*;

// Debug builds use their own names, so they can run beside an installed copy.
const DEV: bool = cfg!(debug_assertions);
pub const CLASS: PCWSTR = if DEV {
    w!("EDSpotifyTrayDev")
} else {
    w!("EDSpotifyTray")
};
pub const MUTEX: PCWSTR = if DEV {
    w!("EDSpotify-dev")
} else {
    w!("EDSpotify-single-instance")
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

pub fn message(text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let text = wide(text);
    unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), w!("EDSpotify"), flags) }
}

fn main() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let here = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = args.get(1);
    let result = match args.first().map(String::as_str) {
        // The installer uses these two.
        Some("--quit") => {
            system::quit_running();
            Ok(())
        }
        Some("--clean-up") => {
            system::clean_up(&here);
            Ok(())
        }
        Some("--replay") => {
            tools::replay(&arg.map(PathBuf::from).unwrap_or_else(journal::default_dir));
            Ok(())
        }
        Some("--meter") => {
            let secs = arg.and_then(|a| a.parse().ok()).unwrap_or(10.0);
            tools::meter(secs).map_err(|e| e.to_string())
        }
        Some(other) => Err(format!("Unknown option {other}")),
        None => tray::run(here).map_err(|e| e.to_string()),
    };
    if let Err(e) = result {
        message(
            &format!("EDSpotify could not continue.\n\n{e}"),
            MB_ICONERROR,
        );
        std::process::exit(1);
    }
}
