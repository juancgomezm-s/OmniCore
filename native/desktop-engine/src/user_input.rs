//! Observe input during an embedded request without retaining keystrokes or coordinates.
//! Native SendInput events are marked with a per-process cookie. A key from anyone
//! else, including another process, interrupts the current request. The mouse never
//! does: people move it, click and scroll elsewhere while the agent works.
//!
//! Windows may insert somebody's movement between our own movement and our click.
//! The observer therefore withholds other mouse events for the instant in which a
//! click, a drag or an open menu depends on the pointer, and discards our own click
//! or wheel event if the pointer is not where it was verified.
//!
//! The hooks exist only while a guarded request runs. Windows silently discards a
//! low-level hook that answers late, so the observer also proves that it still
//! receives events and stops the request when it cannot.
use crate::server::{Error, Result};
use std::{
    cell::Cell,
    sync::{
        Mutex, OnceLock, PoisonError,
        atomic::{
            AtomicBool, AtomicU8, AtomicU32, AtomicU64,
            Ordering::{self, SeqCst},
        },
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM},
    System::Threading::{
        GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    },
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::{
            CallNextHookEx, GetMessageW, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
            PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
            WH_KEYBOARD_LL, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
            WM_MBUTTONUP, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN,
            WM_XBUTTONUP,
        },
    },
};
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetTickCount() -> u32;
    fn GetTickCount64() -> u64;
}

const KEYBOARD: u8 = 1;
const MOUSE: u8 = 2;
/// How long an event may stay unseen before the hooks have to prove they work.
const UNSEEN_GRACE_MS: u32 = 250;
const PROBE_TIMEOUT: Duration = Duration::from_millis(250);
/// The pointer stays ours this long after our own movement, or until our click ends.
const AIM_MS: u64 = 50;
/// Nobody loses the mouse for longer than this, whatever happens to the request.
const HOLD_MS: u64 = 5_000;
const NOWHERE: u64 = u64::MAX;
/// Windows signs with "MSAA" the keys and clicks that its accessibility layer
/// synthesizes for a client, such as Alt+M when we expand a native menu.
const ACCESSIBILITY_TAG: u32 = 0x4141_534d;
const INJECTED_KEY: u32 = 0x10;
const INJECTED_MOUSE: u32 = 1;

static COOKIE: OnceLock<usize> = OnceLock::new();
static EVENTS: AtomicU64 = AtomicU64::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
/// Where our last movement went, and until when the pointer must remain there.
static AIM: AtomicU64 = AtomicU64::new(NOWHERE);
static AIM_UNTIL: AtomicU64 = AtomicU64::new(0);
static HOLD_UNTIL: AtomicU64 = AtomicU64::new(0);
/// Our click missed its point. Its release is discarded with it.
static MISSED: AtomicBool = AtomicBool::new(false);
static DISCARDED: AtomicU64 = AtomicU64::new(0);
/// Buttons whose press was withheld: only their release may be withheld too.
static WITHHELD: AtomicU8 = AtomicU8::new(0);
/// Presses by somebody else that reached Windows and may have changed the focus.
static PRESSES: AtomicU64 = AtomicU64::new(0);
/// System tick of the newest event delivered to the hooks, and which of them
/// answered since the last probe. Neither says what the event was.
static SEEN_TICK: AtomicU32 = AtomicU32::new(0);
static ANSWERED: AtomicU8 = AtomicU8::new(0);
static OBSERVER: Mutex<Option<Observer>> = Mutex::new(None);
thread_local! {
    static EXPECTED: Cell<Option<u64>> = const { Cell::new(None) };
    static PRESSED: Cell<u64> = const { Cell::new(0) };
}

pub(crate) fn cookie() -> usize {
    *COOKIE.get_or_init(|| (uuid::Uuid::new_v4().as_u128() as usize) | 1)
}
pub(crate) fn inherit_cookie(cookie: usize) {
    if cookie != 0 {
        let _ = COOKIE.set(cookie);
    }
}

/// Remote input paths may narrow dwExtraInfo to 32 bits.
fn own(extra: usize) -> bool {
    COOKIE
        .get()
        .is_some_and(|cookie| extra as u32 == *cookie as u32)
}
fn accessibility(extra: usize, injected: bool) -> bool {
    injected && extra as u32 == ACCESSIBILITY_TAG
}
fn key_event(extra: usize, injected: bool) {
    if !own(extra) && !accessibility(extra, injected) {
        EVENTS.fetch_add(1, Ordering::Release);
    }
}
fn pack((x, y): (i32, i32)) -> u64 {
    (x as u32 as u64) << 32 | y as u32 as u64
}
/// Decide whether Windows must ignore a mouse event. It never interrupts.
fn pointer_event(message: u32, at: (i32, i32), data: u32, own: bool, now: u64) -> bool {
    let button = match message {
        WM_LBUTTONDOWN | WM_LBUTTONUP => 1,
        WM_RBUTTONDOWN | WM_RBUTTONUP => 2,
        WM_MBUTTONDOWN | WM_MBUTTONUP => 4,
        WM_XBUTTONDOWN | WM_XBUTTONUP => 8 << (data >> 16 & 1),
        _ => 0,
    };
    let release = matches!(
        message,
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP
    );
    if own {
        if message == WM_MOUSEMOVE {
            AIM.store(pack(at), SeqCst);
            AIM_UNTIL.store(now + AIM_MS, SeqCst);
            MISSED.store(false, SeqCst);
            return false;
        }
        if release {
            AIM_UNTIL.store(0, SeqCst);
            return MISSED.load(SeqCst);
        }
        let aim = AIM.load(SeqCst);
        let (x, y) = ((aim >> 32) as u32 as i32, aim as u32 as i32);
        if MISSED.load(SeqCst) || aim != NOWHERE && (at.0.abs_diff(x) > 2 || at.1.abs_diff(y) > 2) {
            MISSED.store(true, SeqCst);
            DISCARDED.fetch_add(1, SeqCst);
            return true;
        }
        return false;
    }
    if release {
        return WITHHELD.fetch_and(!button, SeqCst) & button != 0;
    }
    let held = now < AIM_UNTIL.load(SeqCst).max(HOLD_UNTIL.load(SeqCst));
    if button != 0 {
        if held {
            WITHHELD.fetch_or(button, SeqCst);
        } else {
            WITHHELD.fetch_and(!button, SeqCst);
            PRESSES.fetch_add(1, SeqCst);
        }
    }
    held
}
fn delivered(source: u8, tick: u32) {
    SEEN_TICK.store(tick, Ordering::Release);
    ANSWERED.fetch_or(source, Ordering::Release);
}

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && l.0 != 0 {
        let event = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        delivered(KEYBOARD, event.time);
        key_event(event.dwExtraInfo, event.flags.0 & INJECTED_KEY != 0);
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && l.0 != 0 {
        let event = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
        delivered(MOUSE, event.time);
        let at = (event.pt.x, event.pt.y);
        let own = own(event.dwExtraInfo);
        let ours = accessibility(event.dwExtraInfo, event.flags & INJECTED_MOUSE != 0);
        if !own
            && event.flags & INJECTED_MOUSE == 0
            && crate::indicator::physical_cancel_click(w.0 as u32, at.0, at.1)
        {
            return LRESULT(1);
        }
        if !ours
            && pointer_event(w.0 as u32, at, event.mouseData, own, unsafe {
                GetTickCount64()
            })
        {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

struct Observer {
    thread: JoinHandle<()>,
    id: u32,
    users: usize,
}

fn unavailable(message: &str) -> Error {
    Error::new("INPUT_MONITOR_UNAVAILABLE", message)
}

fn start() -> std::result::Result<Observer, String> {
    let _ = cookie();
    AIM.store(NOWHERE, SeqCst);
    AIM_UNTIL.store(0, SeqCst);
    MISSED.store(false, SeqCst);
    WITHHELD.store(0, SeqCst);
    let (ready, received) = mpsc::sync_channel(1);
    let thread = std::thread::Builder::new()
        .name("omnidesktop-input-observer".into())
        .spawn(move || unsafe {
            // Low-level hooks execute on this thread's message loop. No I/O,
            // window queries or blocking locks occur in their callbacks. Its
            // priority keeps them within the system timeout on a busy machine.
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            let mut message = MSG::default();
            let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
            let module = HINSTANCE(GetModuleHandleW(std::ptr::null()) as *mut _);
            let keyboard = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(module), 0)
            {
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
            let mut ended = 0;
            if ready.send(Ok(GetCurrentThreadId())).is_ok() {
                loop {
                    ended = GetMessageW(&mut message, None, 0, 0).0;
                    if ended <= 0 {
                        break;
                    }
                }
            }
            let _ = UnhookWindowsHookEx(mouse);
            let _ = UnhookWindowsHookEx(keyboard);
            RUNNING.store(false, Ordering::Release);
            if ended < 0 {
                // Treat an unexpected termination as an interruption.
                EVENTS.fetch_add(1, Ordering::Release);
            }
        })
        .map_err(|e| e.to_string())?;
    let id = received
        .recv_timeout(Duration::from_secs(2))
        .map_err(|e| e.to_string())??;
    Ok(Observer {
        thread,
        id,
        users: 1,
    })
}

/// Nothing is cached after a failure: the next request installs the hooks again.
fn acquire() -> Result<()> {
    let mut slot = OBSERVER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(observer) = slot.as_mut() {
        if !observer.thread.is_finished() && RUNNING.load(Ordering::Acquire) {
            observer.users += 1;
            return Ok(());
        }
        return Err(unavailable(
            "El observador anterior todavía no se ha liberado.",
        ));
    }
    *slot = Some(start().map_err(|reason| {
        unavailable("No fue posible observar la intervención humana.")
            .context(serde_json::json!({"detail":reason}))
    })?);
    SEEN_TICK.store(last_input().unwrap_or_default(), Ordering::Release);
    Ok(())
}

fn release() {
    let mut slot = OBSERVER.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(observer) = slot.as_mut() else {
        return;
    };
    observer.users -= 1;
    if observer.users > 0 {
        return;
    }
    let observer = slot.take().unwrap();
    let asked = unsafe { PostThreadMessageW(observer.id, WM_QUIT, WPARAM(0), LPARAM(0)) };
    if asked.is_ok() || observer.thread.is_finished() {
        let _ = observer.thread.join();
    }
}

fn last_input() -> Option<u32> {
    let mut last = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe { GetLastInputInfo(&mut last) }
        .as_bool()
        .then_some(last.dwTime)
}

/// Windows counted input that no hook received. Ticks wrap and are coarse.
fn unseen(last: u32, seen: u32, now: u32) -> bool {
    (last.wrapping_sub(seen) as i32) > 32 && now.wrapping_sub(last) >= UNSEEN_GRACE_MS
}

fn observing() -> bool {
    if !RUNNING.load(Ordering::Acquire) {
        return false;
    }
    let Some(last) = last_input() else {
        return true;
    };
    if !unseen(last, SEEN_TICK.load(Ordering::Acquire), unsafe {
        GetTickCount()
    }) {
        return true;
    }
    // Some devices refresh the idle clock without producing an event. Ask the
    // hooks directly, with our own marked and inert events, before concluding
    // that Windows removed them.
    ANSWERED.store(0, Ordering::Release);
    let started = Instant::now();
    if crate::input::probe_observer() {
        while started.elapsed() < PROBE_TIMEOUT {
            if ANSWERED.load(Ordering::Acquire) == KEYBOARD | MOUSE {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    // Fail every later check of this request without probing again.
    RUNNING.store(false, Ordering::Release);
    false
}

/// A scope belongs to the request executing on this thread, not to the legacy
/// resident driver. Read-only requests can continue after cancellation.
pub struct Scope(Option<u64>);
impl Scope {
    pub fn enter() -> Result<Self> {
        acquire()?;
        let stamp = EVENTS.load(Ordering::Acquire);
        let scope = Self(EXPECTED.with(|expected| expected.replace(Some(stamp))));
        if scope.0.is_none() {
            PRESSED.set(PRESSES.load(SeqCst));
        }
        if unsafe { GetAsyncKeyState(27) } < 0 {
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
        release();
    }
}

/// Withhold other mouse events while a drag, a menu or the task switcher depends
/// on the pointer. Keys keep working, Escape included, and so does our own input.
pub struct PointerHold(u64);
pub fn hold_pointer() -> PointerHold {
    let until = unsafe { GetTickCount64() } + HOLD_MS;
    PointerHold(HOLD_UNTIL.swap(until, SeqCst))
}
/// Extend a hold already in place after verifying that its work advances.
pub fn keep_holding_pointer() {
    if HOLD_UNTIL.load(SeqCst) != 0 {
        HOLD_UNTIL.store(unsafe { GetTickCount64() } + HOLD_MS, SeqCst);
    }
}
impl Drop for PointerHold {
    fn drop(&mut self) {
        HOLD_UNTIL.store(self.0, SeqCst);
    }
}

/// Our own clicks and wheel events that the observer discarded so far.
pub(crate) fn discarded() -> u64 {
    DISCARDED.load(SeqCst)
}

/// Somebody clicked since this guarded request began or last asked, perhaps on
/// another window.
pub fn take_click() -> bool {
    let current = PRESSES.load(SeqCst);
    guarded() && PRESSED.replace(current) != current
}

/// True while this thread's request is protected by the observer.
pub fn guarded() -> bool {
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
    if !guarded() {
        return Ok(());
    }
    let observing = interrupted() || observing();
    if interrupted() {
        return Err(Error::new(
            "CANCELLED",
            "El usuario intervino durante el control de escritorio.",
        )
        .context(serde_json::json!({"user_input":true,"automatic_retry":false})));
    }
    if !observing {
        return Err(unavailable(
            "El observador de entrada dejó de responder. Observa el estado antes de continuar.",
        )
        .context(serde_json::json!({"user_input_unknown":true,"automatic_retry":false})));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The counters are process-wide, so the tests that move them take turns.
    static TURN: Mutex<()> = Mutex::new(());
    fn turn() -> std::sync::MutexGuard<'static, ()> {
        TURN.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn counted(event: impl FnOnce()) -> bool {
        let before = EVENTS.load(Ordering::Acquire);
        event();
        before != EVENTS.load(Ordering::Acquire)
    }

    #[test]
    fn only_a_foreign_key_interrupts() {
        let _turn = turn();
        let own = cookie();
        assert!(!counted(|| key_event(own, true)));
        assert!(!counted(|| key_event(own as u32 as usize, true)));
        assert!(counted(|| key_event(0, true)));
        assert!(counted(|| key_event(0, false)));
        assert!(counted(|| key_event(own ^ 2, true)));
        // Windows opening a menu for us is not a person; a keyboard is.
        assert!(!counted(|| key_event(ACCESSIBILITY_TAG as usize, true)));
        assert!(counted(|| key_event(ACCESSIBILITY_TAG as usize, false)));
    }

    #[test]
    fn the_mouse_never_interrupts_and_is_free_between_our_actions() {
        let _turn = turn();
        let pressed = PRESSES.load(SeqCst);
        assert!(!counted(|| {
            for message in [
                0x200, 0x201, 0x202, 0x204, 0x205, 0x207, 0x208, 0x20a, 0x20b, 0x20c, 0x20e,
            ] {
                assert!(!pointer_event(message, (5, 5), 1 << 16, false, 1_000));
            }
        }));
        assert_eq!(PRESSES.load(SeqCst) - pressed, 4);
    }

    #[test]
    fn our_click_lands_where_it_was_verified_or_nowhere() {
        let _turn = turn();
        // Nobody else moves the pointer between our movement and our release.
        assert!(!pointer_event(WM_MOUSEMOVE, (-900, 40), 0, true, 1_000));
        assert!(pointer_event(WM_MOUSEMOVE, (7, 7), 0, false, 1_010));
        assert!(!pointer_event(WM_LBUTTONDOWN, (-901, 41), 0, true, 1_010));
        assert!(pointer_event(WM_LBUTTONDOWN, (7, 7), 0, false, 1_020));
        assert!(!pointer_event(WM_LBUTTONUP, (-900, 40), 0, true, 1_020));
        assert!(!pointer_event(WM_MOUSEMOVE, (7, 7), 0, false, 1_030));
        // The release of a withheld press is withheld too, and only that one.
        assert!(pointer_event(WM_LBUTTONUP, (7, 7), 0, false, 1_040));
        assert!(!pointer_event(WM_LBUTTONUP, (7, 7), 0, false, 1_040));
        // A movement that slipped through: the whole click is discarded.
        let before = discarded();
        assert!(!pointer_event(WM_MOUSEMOVE, (100, 100), 0, true, 2_000));
        assert!(pointer_event(WM_LBUTTONDOWN, (400, 100), 0, true, 2_000));
        assert!(pointer_event(WM_LBUTTONUP, (400, 100), 0, true, 2_000));
        assert!(!pointer_event(WM_MOUSEMOVE, (100, 100), 0, true, 2_000));
        assert!(!pointer_event(0x20a, (100, 100), 0, true, 2_000));
        assert_eq!(discarded() - before, 1);
        // Our movement alone does not retain the pointer for long.
        assert!(!pointer_event(
            WM_MOUSEMOVE,
            (7, 7),
            0,
            false,
            2_000 + AIM_MS
        ));
        AIM.store(NOWHERE, SeqCst);
        AIM_UNTIL.store(0, SeqCst);
    }

    #[test]
    fn a_hold_withholds_the_mouse_and_expires() {
        let _turn = turn();
        let now = || unsafe { GetTickCount64() };
        {
            let _outer = hold_pointer();
            drop(hold_pointer());
            assert!(pointer_event(WM_MOUSEMOVE, (7, 7), 0, false, now()));
            assert!(!pointer_event(
                WM_MOUSEMOVE,
                (7, 7),
                0,
                false,
                now() + HOLD_MS + 100
            ));
            // A button pressed before the hold is never left stuck.
            assert!(!pointer_event(WM_RBUTTONUP, (7, 7), 0, false, now()));
        }
        assert!(!pointer_event(WM_MOUSEMOVE, (7, 7), 0, false, now()));
        keep_holding_pointer();
        assert_eq!(HOLD_UNTIL.load(SeqCst), 0);
    }

    #[test]
    fn only_old_undelivered_input_questions_the_hooks() {
        assert!(!unseen(1_000, 1_000, 9_000));
        assert!(!unseen(1_010, 1_000, 9_000), "tick granularity");
        assert!(!unseen(2_000, 1_000, 2_100), "still being delivered");
        assert!(unseen(2_000, 1_000, 2_250));
        assert!(!unseen(1_000, 2_000, 9_000), "the hooks are ahead");
        assert!(unseen(100, u32::MAX - 100, 400), "ticks wrap");
    }

    /// Uses the real desktop: inert events only, no click and no key press.
    #[test]
    #[ignore = "requires an unlocked interactive desktop without other input"]
    fn live_hooks_ignore_the_mouse_obey_keys_and_detect_removal() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
            MOUSEEVENTF_HWHEEL, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput, VIRTUAL_KEY,
        };
        let _turn = turn();
        let send = |r#type, data| unsafe {
            let event = INPUT {
                r#type,
                Anonymous: data,
            };
            assert_eq!(SendInput(&[event], std::mem::size_of::<INPUT>() as i32), 1);
            std::thread::sleep(Duration::from_millis(60));
        };
        let mouse = |dx, data, flags| {
            let mi = MOUSEINPUT {
                dx,
                mouseData: data,
                dwFlags: flags,
                ..Default::default()
            };
            send(INPUT_MOUSE, INPUT_0 { mi });
        };
        // The release of an unassigned key and 1/120 of a horizontal notch.
        let key = || {
            let ki = KEYBDINPUT {
                wVk: VIRTUAL_KEY(0xe8),
                dwFlags: KEYEVENTF_KEYUP,
                ..Default::default()
            };
            send(INPUT_KEYBOARD, INPUT_0 { ki });
        };
        for round in 0..3 {
            let scope = Scope::enter().unwrap();
            for step in 0..20 {
                mouse(if step % 2 == 0 { 40 } else { -40 }, 0, MOUSEEVENTF_MOVE);
                check().unwrap();
            }
            mouse(0, 1, MOUSEEVENTF_HWHEEL);
            check().unwrap();
            assert!(!scope.interrupted(), "mouse in round {round}");
            {
                use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
                let at = || {
                    let mut at = POINT::default();
                    unsafe { GetCursorPos(&mut at) }.unwrap();
                    (at.x, at.y)
                };
                let _hold = hold_pointer();
                let before = at();
                mouse(40, 0, MOUSEEVENTF_MOVE);
                assert_eq!(at(), before, "a held pointer stays in round {round}");
            }
            key();
            assert!(scope.interrupted(), "key in round {round}");
            assert_eq!(check().unwrap_err().value()["code"], "CANCELLED");
            drop(scope);
            assert!(check().is_ok());
            assert!(OBSERVER.lock().unwrap().is_none(), "hooks are removed");
        }
        // A healthy observer answers the probe even if the idle clock is ahead.
        let scope = Scope::enter().unwrap();
        mouse(1, 0, MOUSEEVENTF_MOVE);
        std::thread::sleep(Duration::from_millis(300));
        SEEN_TICK.store(last_input().unwrap().wrapping_sub(5_000), Ordering::Release);
        check().unwrap();
        // Suspend delivery the way Windows does: the thread lives, the hooks do not.
        let id = OBSERVER.lock().unwrap().as_ref().unwrap().id;
        unsafe { PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)) }.unwrap();
        while RUNNING.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
        RUNNING.store(true, Ordering::Release);
        std::thread::sleep(Duration::from_millis(60)); // Beyond the tick granularity.
        mouse(-1, 0, MOUSEEVENTF_MOVE);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(
            check().unwrap_err().value()["code"],
            "INPUT_MONITOR_UNAVAILABLE"
        );
        drop(scope);
        // The next request starts a new observer.
        drop(Scope::enter().unwrap());
    }
}
