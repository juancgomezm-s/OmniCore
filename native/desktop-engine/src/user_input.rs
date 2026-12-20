//! Observe input during an embedded request without retaining keystrokes or coordinates.
//! Native SendInput events are marked with a per-process cookie. Other input,
//! including input injected by another process, interrupts the current request.
use crate::server::{Error, Result};
use std::{
    cell::Cell,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};
use windows::Win32::{
    Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM},
    UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, SetWindowsHookExW,
        UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
    },
};
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

static COOKIE: OnceLock<usize> = OnceLock::new();
static EVENTS: AtomicU64 = AtomicU64::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
static STARTED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
thread_local! {
    static EXPECTED: Cell<Option<u64>> = const { Cell::new(None) };
}

pub(crate) fn cookie() -> usize {
    *COOKIE.get_or_init(|| (uuid::Uuid::new_v4().as_u128() as usize) | 1)
}
pub(crate) fn inherit_cookie(cookie: usize) {
    if cookie != 0 {
        let _ = COOKIE.set(cookie);
    }
}

fn record(extra: usize) {
    if COOKIE.get().is_none_or(|cookie| extra != *cookie) {
        EVENTS.fetch_add(1, Ordering::Release);
    }
}

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && l.0 != 0 {
        record(unsafe { (*(l.0 as *const KBDLLHOOKSTRUCT)).dwExtraInfo });
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && l.0 != 0 {
        record(unsafe { (*(l.0 as *const MSLLHOOKSTRUCT)).dwExtraInfo });
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

fn start() -> Result<()> {
    let result = STARTED.get_or_init(|| {
        let _ = cookie();
        let (ready, received) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("omnidesktop-input-observer".into())
            .spawn(move || unsafe {
                // Low-level hooks execute on this thread's message loop. No I/O,
                // window queries or blocking locks occur in their callbacks.
                let module = HINSTANCE(GetModuleHandleW(std::ptr::null()) as *mut _);
                let keyboard =
                    match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(module), 0) {
                        Ok(hook) => hook,
                        Err(e) => {
                            let _ = ready.send(Err(e.to_string()));
                            return;
                        }
                    };
                let mouse = match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), Some(module), 0) {
                    Ok(hook) => hook,
                    Err(e) => {
                        let _ = UnhookWindowsHookEx(keyboard);
                        let _ = ready.send(Err(e.to_string()));
                        return;
                    }
                };
                RUNNING.store(true, Ordering::Release);
                if ready.send(Ok(())).is_ok() {
                    let mut message = MSG::default();
                    while GetMessageW(&mut message, None, 0, 0).0 > 0 {}
                }
                let _ = UnhookWindowsHookEx(mouse);
                let _ = UnhookWindowsHookEx(keyboard);
                RUNNING.store(false, Ordering::Release);
                // Treat an unexpected termination as an interruption.
                EVENTS.fetch_add(1, Ordering::Release);
            })
            .map_err(|e| e.to_string())?;
        received
            .recv_timeout(Duration::from_secs(2))
            .map_err(|e| e.to_string())?
    });
    result.as_ref().map_err(|reason| {
        Error::new(
            "INPUT_MONITOR_UNAVAILABLE",
            "No fue posible observar la intervención humana.",
        )
        .context(serde_json::json!({"detail":reason}))
    })?;
    if !RUNNING.load(Ordering::Acquire) {
        return Err(Error::new(
            "INPUT_MONITOR_UNAVAILABLE",
            "El observador de entrada dejó de funcionar.",
        ));
    }
    Ok(())
}

/// A scope belongs to the request executing on this thread, not to the legacy
/// resident driver. Read-only requests can continue after cancellation.
pub struct Scope(Option<u64>);
impl Scope {
    pub fn enter() -> Result<Self> {
        start()?;
        let stamp = EVENTS.load(Ordering::Acquire);
        let scope = Self(EXPECTED.with(|expected| expected.replace(Some(stamp))));
        if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(27) } < 0 {
            interrupt();
        }
        Ok(scope)
    }
    pub fn interrupted(&self) -> bool {
        interrupted()
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        EXPECTED.with(|expected| expected.set(self.0));
    }
}

pub(crate) fn guarded() -> bool {
    EXPECTED.with(|expected| expected.get().is_some())
}

pub(crate) fn interrupted() -> bool {
    EXPECTED.with(|expected| {
        expected
            .get()
            .is_some_and(|stamp| stamp != EVENTS.load(Ordering::Acquire))
    })
}

pub(crate) fn interrupt() {
    EVENTS.fetch_add(1, Ordering::Release);
}

pub(crate) fn check() -> Result<()> {
    if interrupted() {
        return Err(Error::new(
            "CANCELLED",
            "El usuario intervino durante el control de escritorio.",
        )
        .context(serde_json::json!({"user_input":true,"automatic_retry":false})));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_input_does_not_cancel_but_other_input_does() {
        let own = cookie();
        let previous = EXPECTED.with(|v| v.replace(Some(EVENTS.load(Ordering::Acquire))));
        let scope = Scope(previous);
        record(own);
        assert!(!scope.interrupted());
        record(0);
        assert!(scope.interrupted());
        assert!(check().is_err());
        drop(scope);
        assert!(check().is_ok());
    }
}
