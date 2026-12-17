//! The settings window. Every change is saved and applied straight away, so
//! there is no OK or Apply button.
use crate::app::App;
use crate::config::{Config, Kind};
use crate::tray::{load_icon, with_app};
use crate::{message, system, wide};
use std::cell::RefCell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("EDSpotifySettings");

/// Missing from the windows crate, which only has the progress bar version.
const TBM_GETPOS: u32 = WM_USER;

const ID_STARTUP: usize = 100;
const ID_TEST: usize = 101;
const ID_FILE: usize = 102;
const ID_DEFAULTS: usize = 103;
const ID_TEST_STATIC: usize = 104;
/// Checkbox n has id ID_CHECK + n.
const ID_CHECK: usize = 200;

/// On/off settings: section, key, text, current value.
type Check = (
    &'static str,
    &'static str,
    &'static str,
    fn(&Config) -> bool,
);

const CHECKS: [Check; 9] = [
    (
        "general",
        "enabled",
        "Turn Spotify down during game events",
        |c| c.enabled,
    ),
    (
        "general",
        "mute_game_music",
        "Mute Elite's own music while Spotify plays",
        |c| c.mute_game_music,
    ),
    (
        "general",
        "check_for_updates",
        "Check for updates once a day",
        |c| c.check_for_updates,
    ),
    ("enabled", "jump", "Jumps", |c| c.kind_on(Kind::Jump)),
    ("enabled", "combat", "Combat", |c| c.kind_on(Kind::Combat)),
    ("enabled", "alert", "Alerts", |c| c.kind_on(Kind::Alert)),
    ("enabled", "docking", "Docking", |c| {
        c.kind_on(Kind::Docking)
    }),
    (
        "static",
        "danger",
        "Interdictions, emergency drops and damage",
        |c| c.static_danger,
    ),
    ("static", "hyperspace", "Hyperspace, more lightly", |c| {
        c.static_hyperspace
    }),
];
/// Index in CHECKS of the first kind; kinds line up with the first sliders.
const FIRST_KIND: usize = 3;
const FIRST_STATIC: usize = FIRST_KIND + Kind::ALL.len();

struct Slider {
    section: &'static str,
    key: &'static str,
    /// Empty when a checkbox labels the row instead.
    label: &'static str,
    unit: &'static str,
    /// Range in steps, and what one step is worth.
    min: i32,
    max: i32,
    step: f64,
    value: fn(&Config) -> f64,
}

const fn level(key: &'static str, value: fn(&Config) -> f64) -> Slider {
    Slider {
        section: "levels",
        key,
        label: "",
        unit: "%",
        min: 0,
        max: 100,
        step: 1.0,
        value,
    }
}

const fn time(
    key: &'static str,
    label: &'static str,
    (min, max, step): (i32, i32, f64),
    value: fn(&Config) -> f64,
) -> Slider {
    Slider {
        section: "general",
        key,
        label,
        unit: " s",
        min,
        max,
        step,
        value,
    }
}

const SLIDERS: [Slider; 9] = [
    level("jump", |c| c.level(Kind::Jump) as f64 * 100.0),
    level("combat", |c| c.level(Kind::Combat) as f64 * 100.0),
    level("alert", |c| c.level(Kind::Alert) as f64 * 100.0),
    level("docking", |c| c.level(Kind::Docking) as f64 * 100.0),
    Slider {
        section: "static",
        label: "Static volume",
        ..level("volume", |c| c.static_volume as f64 * 100.0)
    },
    time("fade_down", "Fade down over", (1, 60, 0.05), |c| {
        c.fade_down
    }),
    time(
        "release_delay",
        "Wait before fading up",
        (0, 50, 0.1),
        |c| c.release_delay,
    ),
    time("fade_up", "Fade up over", (1, 100, 0.1), |c| c.fade_up),
    time(
        "spotify_stopped_after",
        "Spotify counts as stopped after",
        (1, 60, 1.0),
        |c| c.stopped_after,
    ),
];

impl Slider {
    fn position(&self, cfg: &Config) -> i32 {
        (((self.value)(cfg) / self.step).round() as i32).clamp(self.min, self.max)
    }

    /// The value as written to the settings file, such as 25 or 0.25.
    fn number(&self, position: i32) -> String {
        let s = format!("{:.2}", position as f64 * self.step);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }

    fn text(&self, position: i32) -> String {
        self.number(position) + self.unit
    }
}

struct Window {
    hwnd: HWND,
    font: HFONT,
    checks: Vec<HWND>,
    startup: HWND,
    sliders: Vec<(HWND, HWND)>,
}

thread_local!(static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) });

/// Copy something out of the window's data, so that nothing stays borrowed
/// while messages are sent.
fn get<R>(f: impl FnOnce(&Window) -> R) -> Option<R> {
    WINDOW.with(|w| w.borrow().as_ref().map(f))
}

pub fn handle() -> Option<HWND> {
    get(|w| w.hwnd)
}

pub fn open() {
    if handle().is_none() && create().is_err() {
        return;
    }
    refresh();
    if let Some(hwnd) = handle() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

/// Lays controls out in units that match pixels at 100% scaling.
struct Layout {
    parent: HWND,
    font: HFONT,
    dpi: i32,
}

impl Layout {
    fn add(
        &self,
        class: PCWSTR,
        text: &str,
        style: u32,
        id: usize,
        (x, y, w, h): (i32, i32, i32, i32),
    ) -> windows::core::Result<HWND> {
        let text = wide(text);
        let px = |v: i32| v * self.dpi / 96;
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                PCWSTR(text.as_ptr()),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                px(x),
                px(y),
                px(w),
                px(h),
                self.parent,
                HMENU(id as _),
                GetModuleHandleW(None)?,
                None,
            )?;
            SendMessageW(hwnd, WM_SETFONT, WPARAM(self.font.0 as _), LPARAM(1));
            Ok(hwnd)
        }
    }

    fn label(&self, text: &str, area: (i32, i32, i32, i32)) -> windows::core::Result<HWND> {
        self.add(w!("STATIC"), text, 0, 0, area)
    }

    fn check(&self, text: &str, id: usize, y: i32, w: i32) -> windows::core::Result<HWND> {
        let style = WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32;
        self.add(w!("BUTTON"), text, style, id, (20, y, w, 22))
    }

    fn button(&self, text: &str, id: usize, x: i32, y: i32, w: i32) -> windows::core::Result<HWND> {
        self.add(w!("BUTTON"), text, WS_TABSTOP.0, id, (x, y, w, 28))
    }

    fn slider(&self, s: &Slider, y: i32) -> windows::core::Result<(HWND, HWND)> {
        let style = WS_TABSTOP.0 | TBS_NOTICKS;
        let bar = self.add(TRACKBAR_CLASSW, s.key, style, 0, (220, y, 190, 26))?;
        let range = (s.min, s.max);
        unsafe {
            SendMessageW(bar, TBM_SETRANGEMIN, WPARAM(0), LPARAM(range.0 as _));
            SendMessageW(bar, TBM_SETRANGEMAX, WPARAM(0), LPARAM(range.1 as _));
            let page = ((range.1 - range.0) / 10).max(1);
            SendMessageW(bar, TBM_SETPAGESIZE, WPARAM(0), LPARAM(page as _));
        }
        Ok((bar, self.label("", (418, y + 3, 52, 20))?))
    }
}

fn create() -> windows::core::Result<()> {
    unsafe {
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
        });
        let instance = GetModuleHandleW(None)?;
        // Registering again after the window was closed fails harmlessly.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: load_icon(false),
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as _),
            ..Default::default()
        });
        let dpi = GetDpiForSystem();
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut r = RECT {
            right: 486 * dpi as i32 / 96,
            bottom: 614 * dpi as i32 / 96,
            ..Default::default()
        };
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), dpi);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let x = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
        let y = (GetSystemMetrics(SM_CYSCREEN) - h) / 2;
        let title = w!("EDSpotify settings");
        let ex = WINDOW_EX_STYLE(0);
        let hwnd = CreateWindowExW(
            ex, CLASS, title, style, x, y, w, h, None, None, instance, None,
        )?;
        let built = build(hwnd, dpi as i32);
        if built.is_err() {
            let _ = DestroyWindow(hwnd);
        }
        let window = built?;
        WINDOW.with(|w| *w.borrow_mut() = Some(window));
    }
    Ok(())
}

fn build(hwnd: HWND, dpi: i32) -> windows::core::Result<Window> {
    let font = unsafe {
        let mut m = NONCLIENTMETRICSW {
            cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            m.cbSize,
            Some(&mut m as *mut _ as _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        CreateFontIndirectW(&m.lfMessageFont)
    };
    let l = Layout {
        parent: hwnd,
        font,
        dpi,
    };
    // Created top to bottom, because that is also the order Tab follows.
    let (mut checks, mut sliders) = (vec![], vec![]);
    for (i, c) in CHECKS[..FIRST_KIND].iter().enumerate() {
        checks.push(l.check(c.2, ID_CHECK + i, 14 + 26 * i as i32, 440)?);
    }
    let startup = l.check("Start EDSpotify with Windows", ID_STARTUP, 92, 440)?;

    l.label("Spotify volume during:", (20, 130, 440, 20))?;
    for (i, c) in CHECKS[FIRST_KIND..FIRST_STATIC].iter().enumerate() {
        let y = 154 + 30 * i as i32;
        checks.push(l.check(c.2, ID_CHECK + FIRST_KIND + i, y, 190)?);
        sliders.push(l.slider(&SLIDERS[i], y)?);
    }
    l.label("Radio static over the music during:", (20, 288, 440, 20))?;
    for (i, c) in CHECKS[FIRST_STATIC..].iter().enumerate() {
        checks.push(l.check(c.2, ID_CHECK + FIRST_STATIC + i, 310 + 26 * i as i32, 440)?);
    }
    for (i, s) in SLIDERS[sliders.len()..].iter().enumerate() {
        let y = if i == 0 { 366 } else { 394 + 30 * i as i32 };
        if i == 1 {
            l.label("Timing:", (20, 402, 440, 20))?;
        }
        l.label(s.label, (20, y + 3, 196, 20))?;
        sliders.push(l.slider(s, y)?);
    }
    l.button("Test (3 seconds)", ID_TEST, 20, 566, 106)?;
    l.button("Test static", ID_TEST_STATIC, 133, 566, 106)?;
    l.button("Edit event list...", ID_FILE, 246, 566, 106)?;
    l.button("Restore defaults", ID_DEFAULTS, 359, 566, 106)?;
    Ok(Window {
        hwnd,
        font,
        checks,
        startup,
        sliders,
    })
}

fn set_text(hwnd: HWND, text: &str) {
    let text = wide(text);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(text.as_ptr()));
    }
}

/// Show the current settings, which the tray menu or a text editor may have
/// changed.
pub fn refresh() {
    let Some((checks, startup, sliders)) =
        get(|w| (w.checks.clone(), w.startup, w.sliders.clone()))
    else {
        return;
    };
    let Some((on, positions)) = with_app(|a| {
        a.load_config();
        let on = CHECKS.map(|c| c.3(&a.cfg));
        let positions: Vec<i32> = SLIDERS.iter().map(|s| s.position(&a.cfg)).collect();
        (on, positions)
    }) else {
        return;
    };
    let tick = |hwnd: HWND, on: bool| unsafe {
        SendMessageW(hwnd, BM_SETCHECK, WPARAM(on as usize), LPARAM(0));
    };
    for (hwnd, on) in checks.into_iter().zip(on) {
        tick(hwnd, on);
    }
    tick(startup, system::starts_with_windows());
    for (i, (bar, label)) in sliders.into_iter().enumerate() {
        unsafe {
            SendMessageW(bar, TBM_SETPOS, WPARAM(1), LPARAM(positions[i] as _));
            if let Some(&on) = on[FIRST_KIND..FIRST_STATIC].get(i) {
                let _ = EnableWindow(bar, on);
            }
        }
        set_text(label, &SLIDERS[i].text(positions[i]));
    }
}

fn slider_moved(bar: HWND, dragging: bool) {
    let found = get(|w| {
        let i = w.sliders.iter().position(|s| s.0 == bar)?;
        Some((i, w.sliders[i].1))
    });
    let Some((i, label)) = found.flatten() else {
        return;
    };
    let position = unsafe { SendMessageW(bar, TBM_GETPOS, WPARAM(0), LPARAM(0)).0 as i32 };
    let s = &SLIDERS[i];
    set_text(label, &s.text(position));
    // Save once at the end of a drag rather than at every step along the way.
    if !dragging {
        with_app(|a| a.change_config(s.section, s.key, &s.number(position)));
    }
}

fn restore_defaults() {
    let question = "Put every setting in this window back to its default?\n\n\
                    Your event list stays as it is.";
    if message(question, MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
        return;
    }
    let cfg = Config::parse("");
    with_app(|a| {
        for (section, key, _, value) in CHECKS {
            a.change_config(section, key, yes_no(value(&cfg)));
        }
        for s in &SLIDERS {
            a.change_config(s.section, s.key, &s.number(s.position(&cfg)));
        }
    });
    refresh();
}

pub fn yes_no(on: bool) -> &'static str {
    if on {
        "yes"
    } else {
        "no"
    }
}

fn clicked(id: usize, control: HWND) {
    let on = || unsafe { SendMessageW(control, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1 };
    match id {
        ID_STARTUP => {
            system::set_start_with_windows(on());
            refresh();
        }
        ID_TEST => {
            with_app(App::test);
            crate::tray::wake();
        }
        ID_TEST_STATIC => {
            with_app(App::test_static);
            crate::tray::wake();
        }
        ID_FILE => {
            let Some(path) = with_app(|a| a.config_file()) else {
                return;
            };
            let path = wide(&path.to_string_lossy());
            let path = PCWSTR(path.as_ptr());
            unsafe { ShellExecuteW(None, w!("open"), path, None, None, SW_SHOWNORMAL) };
        }
        ID_DEFAULTS => restore_defaults(),
        _ => {
            if let Some((section, key, ..)) = id.checked_sub(ID_CHECK).and_then(|i| CHECKS.get(i)) {
                let value = yes_no(on());
                with_app(|a| a.change_config(section, key, value));
                refresh();
            }
        }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let (id, code) = (wp.0 & 0xffff, (wp.0 >> 16) as u32);
            if id == IDCANCEL.0 as usize {
                // Escape.
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            } else if code == BN_CLICKED {
                clicked(id, HWND(lp.0 as _));
            }
        }
        WM_HSCROLL => {
            let dragging = (wp.0 & 0xffff) as u32 == TB_THUMBTRACK;
            slider_moved(HWND(lp.0 as _), dragging);
        }
        WM_ACTIVATE if wp.0 & 0xffff != 0 => refresh(),
        WM_DESTROY => {
            if let Some(w) = WINDOW.with(|w| w.borrow_mut().take()) {
                unsafe {
                    let _ = DeleteObject(w.font);
                }
            }
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{set_value, DEFAULT};

    #[test]
    fn sliders_round_trip_through_the_file() {
        for s in &SLIDERS {
            for position in s.min..=s.max {
                let text = set_value(DEFAULT, s.section, s.key, &s.number(position));
                assert_eq!(s.position(&Config::parse(&text)), position, "{}", s.key);
            }
        }
    }

    #[test]
    fn default_values_fit_the_sliders_exactly() {
        let cfg = Config::parse("");
        for s in &SLIDERS {
            let shown: f64 = s.number(s.position(&cfg)).parse().unwrap();
            assert!((shown - (s.value)(&cfg)).abs() < 1e-5, "{}", s.key);
        }
    }

    #[test]
    fn checkboxes_round_trip_through_the_file() {
        for (section, key, _, value) in CHECKS {
            for on in [false, true] {
                let text = set_value(DEFAULT, section, key, yes_no(on));
                assert_eq!(value(&Config::parse(&text)), on, "{key}");
            }
        }
    }
}
