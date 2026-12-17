//! Tray icon, menu and message loop. Everything runs on this one thread.
use crate::app::{App, FAST_MS};
use crate::config::Kind;
use crate::settings::{self, yes_no};
use crate::update::{self, Outcome, Version};
use crate::{message, system, wide, CLASS, MUTEX};
use std::cell::RefCell;
use std::path::PathBuf;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second copy, so that starting the app again opens its settings.
const WM_SETTINGS: u32 = WM_APP + 2;
/// An update check has finished.
const WM_UPDATE: u32 = WM_APP + 3;
const TIMER: usize = 1;

const ID_ENABLED: usize = 1;
const ID_MUSIC: usize = 2;
const ID_TEST: usize = 3;
const ID_SETTINGS: usize = 4;
const ID_STARTUP: usize = 5;
const ID_EXIT: usize = 6;
const ID_UPDATE: usize = 7;
const ID_KIND: usize = 10;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// Tooltip and icon state currently on screen.
    static SHOWN: RefCell<(String, bool)> = const { RefCell::new((String::new(), false)) };
    static TASKBAR_CREATED: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
}

/// Run `f` on the app, unless we are already inside it.
pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

/// Icon 1 is the normal one and 2 the ducking one; see build.rs.
pub fn load_icon(ducking: bool) -> HICON {
    let id = PCWSTR((1 + ducking as usize) as _);
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let module = GetModuleHandleW(None).unwrap_or_default();
        LoadImageW(module, id, IMAGE_ICON, w, h, LR_DEFAULTCOLOR)
            .map(|i| HICON(i.0))
            .unwrap_or_default()
    }
}

fn notify(hwnd: HWND, action: NOTIFY_ICON_MESSAGE, icon: HICON, tip: &str) {
    let mut d = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    for (to, from) in d.szTip[..127].iter_mut().zip(tip.encode_utf16()) {
        *to = from;
    }
    unsafe {
        let _ = Shell_NotifyIconW(action, &d);
    }
}

fn update_icon(hwnd: HWND, action: NOTIFY_ICON_MESSAGE) {
    let state = with_app(|a| (format!("EDSpotify - {}", a.status()), a.ducking()));
    let Some(state) = state else { return };
    if action == NIM_MODIFY && SHOWN.with(|s| *s.borrow() == state) {
        return;
    }
    let icon = load_icon(state.1);
    notify(hwnd, action, icon, &state.0);
    unsafe {
        let _ = DestroyIcon(icon);
    }
    SHOWN.with(|s| *s.borrow_mut() = state);
}

fn show_menu(hwnd: HWND) {
    let info = with_app(|a| {
        let kinds = Kind::ALL.map(|k| a.cfg.kind_on(k));
        (
            a.status(),
            a.cfg.enabled,
            a.cfg.mute_game_music,
            a.music_error.clone(),
            kinds,
            a.update,
        )
    });
    let Some((status, enabled, music, error, kinds, newer)) = info else {
        return;
    };
    let startup = system::starts_with_windows();
    // The app must not be borrowed while the menu is open, because ticks keep
    // arriving from inside TrackPopupMenu.
    let choice = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let add = |flags: MENU_ITEM_FLAGS, id: usize, text: &str| {
            let text = wide(text);
            let _ = AppendMenuW(menu, MF_STRING | flags, id, PCWSTR(text.as_ptr()));
        };
        let separator = || drop(AppendMenuW(menu, MF_SEPARATOR, 0, None));
        let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        add(MF_GRAYED, 0, &status);
        if let Some(e) = error {
            add(MF_GRAYED, 0, &format!("Game music: {e}"));
        }
        separator();
        add(check(enabled), ID_ENABLED, "Enabled");
        add(
            check(music),
            ID_MUSIC,
            "Mute game music while Spotify plays",
        );
        separator();
        for (i, k) in Kind::ALL.into_iter().enumerate() {
            add(
                check(kinds[i]),
                ID_KIND + i,
                &format!("Duck for: {}", k.label()),
            );
        }
        separator();
        add(MF_ENABLED, ID_TEST, "Test duck (3 seconds)");
        add(MF_ENABLED, ID_SETTINGS, "Settings...");
        add(check(startup), ID_STARTUP, "Start with Windows");
        let update = match newer {
            Some(v) => format!("Get version {v}..."),
            None => "Check for updates".into(),
        };
        add(MF_ENABLED, ID_UPDATE, &update);
        add(MF_ENABLED, ID_EXIT, "Exit");
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Without this the menu would not close when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, p.x, p.y, 0, hwnd, None);
        let _ = DestroyMenu(menu);
        choice.0 as usize
    };
    match choice {
        ID_ENABLED => {
            with_app(|a| a.change_config("general", "enabled", yes_no(!enabled)));
        }
        ID_MUSIC => {
            with_app(|a| a.change_config("general", "mute_game_music", yes_no(!music)));
        }
        ID_TEST => {
            with_app(App::test);
            wake();
        }
        ID_SETTINGS => settings::open(),
        ID_STARTUP => system::set_start_with_windows(!startup),
        ID_UPDATE if newer.is_some() => open_release_page(),
        ID_UPDATE => update::check(hwnd, WM_UPDATE, true),
        ID_EXIT => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        ID_KIND.. => {
            let i = choice - ID_KIND;
            with_app(|a| a.change_config("enabled", Kind::ALL[i].key(), yes_no(!kinds[i])));
        }
        _ => {}
    }
    settings::refresh();
}

fn open_release_page() {
    unsafe { ShellExecuteW(None, w!("open"), update::PAGE, None, None, SW_SHOWNORMAL) };
}

/// Report an update check. One the user didn't ask for only speaks up when
/// there is something new.
fn update_checked(hwnd: HWND, asked: bool, outcome: Outcome) {
    match outcome {
        Outcome::Newer(v) => {
            let known = with_app(|a| a.update.replace(v)).flatten();
            if asked {
                let text = format!("EDSpotify {v} is available. Open the download page?");
                if message(&text, MB_YESNO | MB_ICONINFORMATION) == IDYES {
                    open_release_page();
                }
            } else if known != Some(v) {
                announce(hwnd, v);
            }
        }
        Outcome::UpToDate if asked => {
            let text = format!("You have the newest version, {}.", Version::current());
            message(&text, MB_ICONINFORMATION);
        }
        Outcome::Failed if asked => {
            message(
                "Could not check for updates. Please try again later.",
                MB_ICONWARNING,
            );
        }
        Outcome::Failed => drop(with_app(App::retry_update_soon)),
        Outcome::UpToDate => {}
    }
}

/// A Windows notification, held back while a full-screen game is running.
fn announce(hwnd: HWND, v: Version) {
    let mut d = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO | NIIF_RESPECT_QUIET_TIME,
        ..Default::default()
    };
    let put = |to: &mut [u16], text: &str| {
        let room = to.len() - 1;
        for (to, from) in to[..room].iter_mut().zip(text.encode_utf16()) {
            *to = from;
        }
    };
    put(&mut d.szInfoTitle, &format!("EDSpotify {v} is available"));
    put(&mut d.szInfo, "Click here to open the download page.");
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

/// Tick again right away instead of at the end of an idle wait.
pub fn wake() {
    unsafe {
        if let Ok(hwnd) = FindWindowW(CLASS, None) {
            SetTimer(hwnd, TIMER, FAST_MS, None);
        }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            if let Some(ms) = with_app(App::tick) {
                unsafe { SetTimer(hwnd, TIMER, ms, None) };
                update_icon(hwnd, NIM_MODIFY);
            }
            if with_app(App::update_due) == Some(true) {
                update::check(hwnd, WM_UPDATE, false);
            }
        }
        WM_TRAY => match lp.0 as u32 {
            WM_LBUTTONUP => settings::open(),
            WM_RBUTTONUP => show_menu(hwnd),
            NIN_BALLOONUSERCLICK => open_release_page(),
            _ => {}
        },
        WM_SETTINGS => settings::open(),
        WM_UPDATE => update_checked(hwnd, wp.0 != 0, Outcome::from_message(lp.0)),
        // Windows is signing out or shutting down.
        WM_ENDSESSION if wp.0 != 0 => unsafe {
            let _ = KillTimer(hwnd, TIMER);
            with_app(App::shut_down);
        },
        WM_DESTROY => unsafe {
            let _ = KillTimer(hwnd, TIMER);
            with_app(App::shut_down);
            notify(hwnd, NIM_DELETE, HICON::default(), "");
            PostQuitMessage(0);
        },
        // Explorer restarted, so the icon has to be added again.
        m if m == TASKBAR_CREATED.with(|t| *t) => update_icon(hwnd, NIM_ADD),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

pub fn run(dir: PathBuf) -> windows::core::Result<()> {
    unsafe {
        let _mutex = CreateMutexW(None, false, MUTEX)?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(CLASS, None) {
                // Let the running copy bring its window to the front.
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let _ = PostMessageW(h, WM_SETTINGS, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        // A hidden normal window rather than a message-only one, so it hears
        // about sign-out and Explorer restarts.
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!("EDSpotify"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            instance,
            None,
        )?;
        let app = App::new(dir)?;
        APP.with(|a| *a.borrow_mut() = Some(app));
        update_icon(hwnd, NIM_ADD);
        SetTimer(hwnd, TIMER, FAST_MS, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            // Tab and Escape in the settings window.
            if settings::handle().is_some_and(|h| IsDialogMessageW(h, &msg).as_bool()) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Release the COM objects before the thread winds down.
        APP.with(|a| a.borrow_mut().take());
    }
    Ok(())
}
