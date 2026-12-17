//! Asks GitHub whether there is a newer release. Nothing is downloaded or
//! installed; the user is pointed to the release page.
use crate::logic::field;
use std::ffi::c_void;
use std::fmt;
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const PAGE: PCWSTR = w!("https://github.com/MFKeegan/EDSpotify/releases/latest");
const HOST: PCWSTR = w!("api.github.com");
const PATH: PCWSTR = w!("/repos/MFKeegan/EDSpotify/releases/latest");

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Version(u16, u16, u16);

impl Version {
    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version(0, 0, 0))
    }

    /// Accepts exactly "1.2.3" or "v1.2.3".
    fn parse(s: &str) -> Option<Version> {
        let mut parts = s.strip_prefix('v').unwrap_or(s).split('.');
        let mut next = || parts.next()?.parse().ok();
        let version = Version(next()?, next()?, next()?);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// What a check found. Travels inside a window message.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Failed,
    UpToDate,
    Newer(Version),
}

impl Outcome {
    fn to_message(self) -> isize {
        match self {
            Outcome::Failed => -1,
            Outcome::UpToDate => 0,
            Outcome::Newer(Version(a, b, c)) => {
                ((a as isize) << 32) | ((b as isize) << 16) | c as isize
            }
        }
    }

    pub fn from_message(n: isize) -> Outcome {
        match n {
            -1 => Outcome::Failed,
            0 => Outcome::UpToDate,
            n => Outcome::Newer(Version((n >> 32) as u16, (n >> 16) as u16, n as u16)),
        }
    }
}

/// Check in the background, then post `message` to the window with `asked` and
/// the outcome.
pub fn check(hwnd: HWND, message: u32, asked: bool) {
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        let outcome = match latest() {
            Ok(Some(v)) if v > Version::current() => Outcome::Newer(v),
            Ok(_) => Outcome::UpToDate,
            Err(_) => Outcome::Failed,
        };
        let result = LPARAM(outcome.to_message());
        unsafe {
            let _ = PostMessageW(HWND(hwnd as _), message, WPARAM(asked as usize), result);
        }
    });
}

/// The newest released version, or None if nothing has been released.
fn latest() -> Result<Option<Version>> {
    let (status, body) = get(HOST, PATH)?;
    match status {
        200 => field(&body, "tag_name")
            .and_then(Version::parse)
            .map(Some)
            .ok_or_else(|| Error::from(E_FAIL)),
        404 => Ok(None),
        _ => Err(E_FAIL.into()),
    }
}

/// Closes a WinHTTP handle when dropped.
struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Handle> {
        if h.is_null() {
            Err(Error::from_win32())
        } else {
            Ok(Handle(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn get(host: PCWSTR, path: PCWSTR) -> Result<(u32, String)> {
    const MAX_BODY: usize = 1 << 20;
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("EDSpotify"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000)?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            host,
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            path,
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;

        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some(&mut status as *mut u32 as _),
            &mut size,
            std::ptr::null_mut(),
        )?;

        let mut body = vec![];
        let mut chunk = [0u8; 8192];
        while body.len() < MAX_BODY {
            let mut read = 0;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr() as _,
                chunk.len() as u32,
                &mut read,
            )?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }
        Ok((status, String::from_utf8_lossy(&body).into_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("v0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("0.99.99"));
        assert_eq!(v("v0.2.0"), v("0.2.0"));
        for bad in ["", "v1", "1.2", "1.2.3.4", "1.2.x", "v1.2.3-beta"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn outcomes_survive_a_window_message() {
        let newest = Outcome::Newer(Version(u16::MAX >> 1, u16::MAX, u16::MAX));
        for o in [
            Outcome::Failed,
            Outcome::UpToDate,
            Outcome::Newer(Version(0, 0, 1)),
            Outcome::Newer(Version(1, 2, 3)),
            newest,
        ] {
            assert_eq!(Outcome::from_message(o.to_message()), o);
        }
    }

    #[test]
    #[ignore = "needs the internet"]
    fn reads_a_real_release() {
        let path = w!("/repos/MFKeegan/Roadie/releases/latest");
        let (status, body) = get(HOST, path).unwrap();
        assert_eq!(status, 200);
        assert!(field(&body, "tag_name").and_then(Version::parse).is_some());
        let missing = w!("/repos/MFKeegan/Roadie/releases/tags/none");
        assert_eq!(get(HOST, missing).unwrap().0, 404);
    }
}
