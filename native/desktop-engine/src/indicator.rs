//! User-visible, non-activating desktop indicator owned by the native driver.
//! Cancellation is latched; notify Host only after owned input has been released.
#![allow(non_snake_case)]
use crate::{
    native::{Handle, Point, Rect},
    server::{Error, Result},
};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    sync::atomic::{AtomicBool, AtomicIsize, Ordering},
    thread::JoinHandle,
};

static CANCELLED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static NOTIFIED: AtomicBool = AtomicBool::new(false);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static FRAME: AtomicIsize = AtomicIsize::new(0);
static BANNER: AtomicIsize = AtomicIsize::new(0);
static CANCEL_BUTTON: AtomicIsize = AtomicIsize::new(0);
static CANCEL_PRESS: AtomicBool = AtomicBool::new(false);
const REFRESH_INDICATOR: u32 = 0x8002;
const CANCEL_CLICK: u32 = 0x8003;
const FRAME_DIP: i32 = 10;
const FRAME_ALPHA: u8 = 230;
const BANNER_ALPHA: u8 = 245;
const TOPMOST_NO_ACTIVATE: u32 = 0x0010 | 0x0040 | 0x0200;
pub const CANCEL_SIGNAL: &str = "OMNICORE_DESKTOP_CANCELLED";
const WIDTH: i32 = 650;
const HEIGHT: i32 = 82;
#[repr(C)]
struct WindowClass {
    size: u32,
    style: u32,
    proc: unsafe extern "system" fn(Handle, u32, usize, isize) -> isize,
    extra: i32,
    window_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    brush: Handle,
    menu: *const u16,
    name: *const u16,
    small_icon: Handle,
}
#[repr(C)]
struct Message {
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: Point,
    private: u32,
}
#[repr(C)]
struct Paint {
    dc: Handle,
    erase: i32,
    rect: Rect,
    restore: i32,
    update: i32,
    reserved: [u8; 32],
}
#[repr(C)]
#[derive(Default)]
struct MonitorInfo {
    size: u32,
    monitor: Rect,
    work: Rect,
    flags: u32,
}
#[repr(C)]
struct MouseHook {
    point: Point,
    mouse_data: u32,
    flags: u32,
    time: u32,
    extra: usize,
}
#[derive(Clone, Copy, PartialEq)]
struct FrameLayout {
    rect: Rect,
    thickness: i32,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(class: *const WindowClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: Handle) -> i32;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: *const std::ffi::c_void,
    ) -> Handle;
    fn DestroyWindow(window: Handle) -> i32;
    fn DefWindowProcW(window: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    fn GetMessageW(message: *mut Message, window: Handle, min: u32, max: u32) -> i32;
    fn TranslateMessage(message: *const Message) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
    fn PostMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> i32;
    fn PostQuitMessage(code: i32);
    fn SetLayeredWindowAttributes(window: Handle, color: u32, alpha: u8, flags: u32) -> i32;
    fn SetWindowDisplayAffinity(window: Handle, affinity: u32) -> i32;
    fn SetWindowPos(
        window: Handle,
        after: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    fn ShowWindow(window: Handle, cmd: i32) -> i32;
    fn SetTimer(window: Handle, id: usize, millis: u32, callback: usize) -> usize;
    fn KillTimer(window: Handle, id: usize) -> i32;
    fn RegisterHotKey(window: Handle, id: i32, mods: u32, key: u32) -> i32;
    fn UnregisterHotKey(window: Handle, id: i32) -> i32;
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetSystemMetrics(index: i32) -> i32;
    fn BeginPaint(window: Handle, paint: *mut Paint) -> Handle;
    fn EndPaint(window: Handle, paint: *const Paint) -> i32;
    fn GetClientRect(window: Handle, rect: *mut Rect) -> i32;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn DrawTextW(dc: Handle, text: *const u16, len: i32, rect: *mut Rect, format: u32) -> i32;
    fn InvalidateRect(window: Handle, rect: *const Rect, erase: i32) -> i32;
    fn SendMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    fn SetWindowRgn(window: Handle, region: Handle, redraw: i32) -> i32;
    fn GetForegroundWindow() -> Handle;
    fn GetWindow(window: Handle, command: u32) -> Handle;
    fn GetWindowRect(window: Handle, rect: *mut Rect) -> i32;
    fn IsWindowVisible(window: Handle) -> i32;
    fn IsIconic(window: Handle) -> i32;
    fn GetWindowTextW(window: Handle, text: *mut u16, count: i32) -> i32;
    fn GetDpiForWindow(window: Handle) -> u32;
    fn MonitorFromWindow(window: Handle, flags: u32) -> Handle;
    fn GetMonitorInfoW(monitor: Handle, info: *mut MonitorInfo) -> i32;
    fn SetThreadDpiAwarenessContext(context: Handle) -> Handle;
    fn SetWindowsHookExW(
        id: i32,
        callback: unsafe extern "system" fn(i32, usize, isize) -> isize,
        instance: Handle,
        thread: u32,
    ) -> Handle;
    fn CallNextHookEx(hook: Handle, code: i32, wparam: usize, lparam: isize) -> isize;
    fn UnhookWindowsHookEx(hook: Handle) -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateSolidBrush(color: u32) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        out: u32,
        clip: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> Handle;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> Handle;
    fn CombineRgn(destination: Handle, first: Handle, second: Handle, mode: i32) -> i32;
    fn CreateRoundRectRgn(
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        ellipse_width: i32,
        ellipse_height: i32,
    ) -> Handle;
}
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(
        window: Handle,
        attribute: u32,
        data: *mut std::ffi::c_void,
        size: u32,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}
pub fn cancelled() -> bool {
    CANCELLED.load(Ordering::SeqCst)
}
pub fn check() -> Result<()> {
    crate::operation::check()?;
    if cancelled() {
        Err(Error::new(
            "CANCELLED",
            "Desktop automation cancelled by the user.",
        ))
    } else {
        Ok(())
    }
}
pub fn target(window: Handle) {
    if TARGET.swap(window, Ordering::SeqCst) != window {
        let banner = BANNER.load(Ordering::SeqCst);
        if banner != 0 {
            unsafe {
                PostMessageW(banner, REFRESH_INDICATOR, 0, 0);
            }
        }
    }
}
const DISMISS_SWITCHER: u32 = 0x8001;

pub fn dismiss_switcher(hwnd: Handle) {
    let banner = BANNER.load(Ordering::SeqCst);
    if banner != 0 && !cancelled() {
        unsafe {
            SendMessageW(banner, DISMISS_SWITCHER, 0, hwnd);
        }
    }
}

pub fn is_owned(window: Handle) -> bool {
    window != 0
        && (window == FRAME.load(Ordering::SeqCst) || window == BANNER.load(Ordering::SeqCst))
}
fn notify_if_safe() {
    if cancelled() && !ACTIVE.load(Ordering::SeqCst) && !NOTIFIED.swap(true, Ordering::SeqCst) {
        eprintln!("{CANCEL_SIGNAL}");
    }
}
pub struct Request;
impl Request {
    pub fn begin() -> Self {
        ACTIVE.store(true, Ordering::SeqCst);
        Self
    }
}
impl Drop for Request {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::SeqCst);
        notify_if_safe();
    }
}
pub fn cancel() {
    CANCELLED.store(true, Ordering::SeqCst);
    notify_if_safe();
}

struct Texts {
    active: &'static str,
    cancel: &'static str,
    select: &'static str,
    window: &'static str,
}
fn texts(locale: &str) -> Texts {
    match locale.split(['-', '_']).next().unwrap_or("es") {
        "en" => Texts {
            active: "OmniDesktop Control is using your computer",
            cancel: "Cancel (Esc)",
            select: "Capture is limited to the selected window",
            window: "Window only",
        },
        "fr" => Texts {
            active: "OmniDesktop Control utilise votre ordinateur",
            cancel: "Annuler (Échap)",
            select: "Capture limitée à la fenêtre sélectionnée",
            window: "Fenêtre uniquement",
        },
        "it" => Texts {
            active: "OmniDesktop Control sta usando il computer",
            cancel: "Annulla (Esc)",
            select: "Acquisizione limitata alla finestra selezionata",
            window: "Solo finestra",
        },
        _ => Texts {
            active: "OmniDesktop Control está usando el equipo",
            cancel: "Cancelar (Esc)",
            select: "Captura limitada a la ventana seleccionada",
            window: "Sólo ventana",
        },
    }
}
struct Ui {
    frame_window: Handle,
    banner: Handle,
    font: Handle,
    small_font: Handle,
    labels: Texts,
    last_target: Handle,
    detail: String,
    ticks: u32,
    foreground: Handle,
    frame: Option<FrameLayout>,
    mouse_hook: Handle,
}
thread_local! {static UI:RefCell<Option<Ui>>=const{RefCell::new(None)};}
unsafe fn fill(dc: Handle, rect: Rect, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        if brush != 0 {
            FillRect(dc, &rect, brush);
            DeleteObject(brush);
        }
    }
}
unsafe fn draw(dc: Handle, text: &str, rect: Rect, font: Handle) {
    unsafe {
        let old = SelectObject(dc, font);
        let value = wide(text);
        let mut rect = rect;
        DrawTextW(dc, value.as_ptr(), -1, &mut rect, 0x20 | 0x4 | 0x8000);
        SelectObject(dc, old);
    }
}
unsafe fn paint(window: Handle) {
    unsafe {
        let mut ps: Paint = zeroed();
        let dc = BeginPaint(window, &mut ps);
        if dc == 0 {
            return;
        }
        UI.with(|state| {
            if let Some(ui) = state.borrow().as_ref() {
                let mut rect = Rect::default();
                GetClientRect(window, &mut rect);
                if window == ui.frame_window {
                    // Only the shaped border is visible. Its center is absent
                    // from the window region, preserving the application's pixels.
                    fill(dc, rect, rgb(43, 22, 86));
                    fill(
                        dc,
                        Rect {
                            left: 2,
                            top: 2,
                            right: rect.right - 2,
                            bottom: rect.bottom - 2,
                        },
                        rgb(171, 121, 255),
                    );
                } else {
                    fill(dc, rect, rgb(83, 43, 137));
                    SetBkMode(dc, 1);
                    SetTextColor(dc, rgb(255, 255, 255));
                    draw(
                        dc,
                        ui.labels.active,
                        Rect {
                            left: 18,
                            top: 12,
                            right: 480,
                            bottom: 38,
                        },
                        ui.font,
                    );
                    SetTextColor(dc, rgb(229, 217, 255));
                    draw(
                        dc,
                        &ui.detail,
                        Rect {
                            left: 18,
                            top: 44,
                            right: 480,
                            bottom: 67,
                        },
                        ui.small_font,
                    );
                }
            }
        });
        EndPaint(window, &ps);
    }
}
fn frame_layout(mut bounds: Rect, screen: Rect, dpi: u32) -> Option<FrameLayout> {
    bounds.left = bounds.left.max(screen.left);
    bounds.top = bounds.top.max(screen.top);
    bounds.right = bounds.right.min(screen.right);
    bounds.bottom = bounds.bottom.min(screen.bottom);
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    if width < 4 || height < 4 {
        return None;
    }
    let border = ((FRAME_DIP * dpi.clamp(96, 768) as i32 + 48) / 96)
        .min((width - 1) / 2)
        .min((height - 1) / 2);
    let rect = Rect {
        left: if bounds.left - border >= screen.left {
            bounds.left - border
        } else {
            bounds.left
        },
        top: if bounds.top - border >= screen.top {
            bounds.top - border
        } else {
            bounds.top
        },
        right: if bounds.right + border <= screen.right {
            bounds.right + border
        } else {
            bounds.right
        },
        bottom: if bounds.bottom + border <= screen.bottom {
            bounds.bottom + border
        } else {
            bounds.bottom
        },
    };
    Some(FrameLayout {
        rect,
        thickness: border,
    })
}

unsafe fn update_frame(ui: &mut Ui, layout: Option<FrameLayout>) {
    unsafe {
        let Some(layout) = layout else {
            ShowWindow(ui.frame_window, 0);
            ui.frame = None;
            return;
        };
        let rect = layout.rect;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let b = layout.thickness;
        if ui.frame != Some(layout) {
            let region = CreateRectRgn(0, 0, width, height);
            let center = CreateRectRgn(b, b, width - b, height - b);
            let success = region != 0
                && center != 0
                && CombineRgn(region, region, center, 4) != 0
                && SetWindowRgn(ui.frame_window, region, 1) != 0;
            if center != 0 {
                DeleteObject(center);
            }
            if !success {
                if region != 0 {
                    DeleteObject(region);
                }
                ShowWindow(ui.frame_window, 0);
                ui.frame = None;
                return;
            }
            ui.frame = Some(layout);
            InvalidateRect(ui.frame_window, std::ptr::null(), 0);
        }
        SetWindowPos(
            ui.frame_window,
            -1,
            rect.left,
            rect.top,
            width,
            height,
            TOPMOST_NO_ACTIVATE,
        );
    }
}

unsafe fn notice_covered(banner: Handle, target: Handle, foreground: Handle) -> bool {
    // GW_HWNDPREV walks toward the top of the z-order. A topmost target
    // can move above the notice without generating a foreground change.
    unsafe {
        let mut above = GetWindow(banner, 3);
        for _ in 0..16 {
            if above == 0 {
                return false;
            }
            if above == target || above == foreground {
                return true;
            }
            above = GetWindow(above, 3);
        }
        false
    }
}

unsafe fn refresh(ui: &mut Ui, target: Handle) {
    unsafe {
        let x = GetSystemMetrics(76);
        let y = GetSystemMetrics(77);
        let screen = Rect {
            left: x,
            top: y,
            right: x.saturating_add(GetSystemMetrics(78)),
            bottom: y.saturating_add(GetSystemMetrics(79)),
        };
        let mut monitor = MonitorInfo {
            size: size_of::<MonitorInfo>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(MonitorFromWindow(target, 1), &mut monitor) == 0 {
            monitor.monitor = Rect {
                left: 0,
                top: 0,
                right: GetSystemMetrics(0),
                bottom: GetSystemMetrics(1),
            };
        }
        let layout = if target == 0 {
            frame_layout(monitor.monitor, screen, 96)
        } else if IsWindowVisible(target) == 0 || IsIconic(target) != 0 {
            None
        } else {
            let mut bounds = Rect::default();
            let dwm = DwmGetWindowAttribute(
                target,
                9,
                (&mut bounds as *mut Rect).cast(),
                size_of::<Rect>() as u32,
            );
            if dwm < 0 && GetWindowRect(target, &mut bounds) == 0 {
                None
            } else {
                frame_layout(bounds, screen, GetDpiForWindow(target))
            }
        };
        update_frame(ui, layout);
        // Both windows stay in the topmost band. Raise the banner last, even
        // when the application itself has just become topmost or foreground.
        let monitor_width = monitor.monitor.right - monitor.monitor.left;
        let x = monitor.monitor.left + (monitor_width - WIDTH).max(0) / 2;
        let y = monitor.monitor.top + 24;
        SetWindowPos(ui.banner, -1, x, y, WIDTH, HEIGHT, TOPMOST_NO_ACTIVATE);
    }
}

// The layered notice is click-through, including its cancel region. A
// non-agent click on Cancel is consumed here; the agent's marked input still goes
// directly to the underlying application. Escape remains available.
/// The request's input observer may sit ahead of the banner's hook. Permit
/// the physical cancel button even when the current action holds the pointer.
pub(crate) fn physical_cancel_click(message: u32, x: i32, y: i32) -> bool {
    if CANCEL_BUTTON.load(Ordering::SeqCst) == 0 {
        return false;
    }
    if message == 0x202 && CANCEL_PRESS.swap(false, Ordering::SeqCst) {
        return true;
    }
    if message != 0x201 || cancelled() {
        return false;
    }
    unsafe {
        let button = CANCEL_BUTTON.load(Ordering::SeqCst);
        let mut rect = Rect::default();
        if button != 0
            && IsWindowVisible(button) != 0
            && GetWindowRect(button, &mut rect) != 0
            && x >= rect.left
            && x < rect.right
            && y >= rect.top
            && y < rect.bottom
        {
            CANCEL_PRESS.store(true, Ordering::SeqCst);
            PostMessageW(BANNER.load(Ordering::SeqCst), CANCEL_CLICK, 0, 0);
            return true;
        }
    }
    false
}
unsafe extern "system" fn cancel_mouse_hook(code: i32, wparam: usize, lparam: isize) -> isize {
    unsafe {
        if code >= 0 && lparam != 0 {
            let event = &*(lparam as *const MouseHook);
            let cookie = crate::user_input::cookie();
            if event.flags & 1 == 0
                && event.extra != cookie
                && event.extra as u32 != cookie as u32
                && physical_cancel_click(wparam as u32, event.point.x, event.point.y)
            {
                return 1;
            }
        }
        CallNextHookEx(0, code, wparam, lparam)
    }
}
unsafe extern "system" fn procedure(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    unsafe {
        match message {
            0xf => {
                paint(window);
                0
            }
            0x14 => 1,
            0x21 => 3, // MA_NOACTIVATE: the indicator never takes the target's keyboard focus.
            0x84 => -1, // HTTRANSPARENT for the frame and notice.
            CANCEL_CLICK => {
                cancel();
                ShowWindow(FRAME.load(Ordering::SeqCst), 0);
                ShowWindow(window, 0);
                0
            }
            0x111 if wparam & 0xffff == 1001 => {
                cancel();
                ShowWindow(FRAME.load(Ordering::SeqCst), 0);
                ShowWindow(window, 0);
                0
            }
            DISMISS_SWITCHER
                if !cancelled()
                    && crate::task_switcher::foreground() == lparam as u64
                    && crate::task_switcher::shell_switcher(lparam as u64) =>
            {
                // The private Escape closes this shell selector without invoking the global cancel hotkey.
                UnregisterHotKey(window, 1);
                let _ = crate::input::task_switcher_input(
                    lparam,
                    crate::input::TaskSwitcherAction::Dismiss,
                );
                std::thread::sleep(std::time::Duration::from_millis(35));
                RegisterHotKey(window, 1, 0x4000, 27);
                0
            }
            0x312 => {
                cancel();
                ShowWindow(FRAME.load(Ordering::SeqCst), 0);
                ShowWindow(window, 0);
                0
            }
            0x113 | REFRESH_INDICATOR => {
                if GetAsyncKeyState(27) < 0 {
                    cancel();
                }
                if cancelled() {
                    ShowWindow(FRAME.load(Ordering::SeqCst), 0);
                    ShowWindow(window, 0);
                    return 0;
                }
                UI.with(|state| {
                    if let Some(ui) = state.borrow_mut().as_mut() {
                        ui.ticks = ui.ticks.wrapping_add(1);
                        let target = TARGET.load(Ordering::SeqCst);
                        let foreground = GetForegroundWindow();
                        let changed = target != ui.last_target;
                        let foreground_changed = foreground != ui.foreground;
                        ui.foreground = foreground;
                        if changed {
                            ui.last_target = target;
                            ui.detail = if target == 0 {
                                ui.labels.select.to_string()
                            } else {
                                let mut title = [0u16; 128];
                                let length =
                                    GetWindowTextW(target, title.as_mut_ptr(), title.len() as i32)
                                        .max(0) as usize;
                                format!(
                                    "{}: {}",
                                    ui.labels.window,
                                    String::from_utf16_lossy(&title[..length.min(title.len())])
                                        .chars()
                                        .take(70)
                                        .collect::<String>()
                                )
                            };
                            InvalidateRect(ui.banner, std::ptr::null(), 0);
                        }
                        // React to actual focus changes on the next 20ms tick.
                        // Reassert topmost order every 100ms for applications
                        // that change their z-order without changing focus.
                        if changed
                            || foreground_changed
                            || message == REFRESH_INDICATOR
                            || ui.ticks.is_multiple_of(5)
                            || notice_covered(ui.banner, target, foreground)
                        {
                            refresh(ui, target);
                        }
                    }
                });
                0
            }
            0x10 => {
                KillTimer(window, 1);
                UnregisterHotKey(window, 1);
                UI.with(|state| {
                    if let Some(ui) = state.borrow_mut().take() {
                        CANCEL_BUTTON.store(0, Ordering::SeqCst);
                        CANCEL_PRESS.store(false, Ordering::SeqCst);
                        UnhookWindowsHookEx(ui.mouse_hook);
                        DestroyWindow(ui.banner);
                        DestroyWindow(ui.frame_window);
                        DeleteObject(ui.font);
                        DeleteObject(ui.small_font);
                    }
                });
                FRAME.store(0, Ordering::SeqCst);
                BANNER.store(0, Ordering::SeqCst);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}
pub struct Indicator {
    window: Handle,
    thread: Option<JoinHandle<()>>,
}
impl Indicator {
    pub fn start(locale: &str) -> Result<Self> {
        let locale = locale.to_string();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::spawn(move || unsafe {
            SetThreadDpiAwarenessContext(-4);
            let instance = GetModuleHandleW(std::ptr::null());
            let name = wide("OmniCoreDesktopIndicator");
            let class = WindowClass {
                size: size_of::<WindowClass>() as u32,
                style: 0,
                proc: procedure,
                extra: 0,
                window_extra: 0,
                instance,
                icon: 0,
                cursor: LoadCursorW(0, 32512usize as *const u16),
                brush: 0,
                menu: std::ptr::null(),
                name: name.as_ptr(),
                small_icon: 0,
            };
            if RegisterClassExW(&class) == 0 {
                let _ = tx.send(Err("Cannot register desktop indicator."));
                return;
            }
            let frame_window = CreateWindowExW(
                0x80000 | 0x20 | 0x8000000 | 0x80 | 0x8,
                name.as_ptr(),
                wide("OmniDesktop Control · Activity frame").as_ptr(),
                0x80000000,
                0,
                0,
                1,
                1,
                0,
                0,
                instance,
                std::ptr::null(),
            );
            let banner = CreateWindowExW(
                0x80000 | 0x20 | 0x8000000 | 0x80 | 0x8,
                name.as_ptr(),
                wide("OmniDesktop Control · OmniCore").as_ptr(),
                0x80000000,
                (GetSystemMetrics(0) - WIDTH) / 2,
                24,
                WIDTH,
                HEIGHT,
                0,
                0,
                instance,
                std::ptr::null(),
            );
            let font = CreateFontW(
                -20,
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                wide("Segoe UI").as_ptr(),
            );
            let small = CreateFontW(
                -15,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                wide("Segoe UI").as_ptr(),
            );
            if frame_window == 0
                || banner == 0
                || font == 0
                || small == 0
                || SetLayeredWindowAttributes(frame_window, 0, FRAME_ALPHA, 2) == 0
                || SetLayeredWindowAttributes(banner, 0, BANNER_ALPHA, 2) == 0
            {
                if banner != 0 {
                    DestroyWindow(banner);
                }
                if frame_window != 0 {
                    DestroyWindow(frame_window);
                }
                if font != 0 {
                    DeleteObject(font);
                }
                if small != 0 {
                    DeleteObject(small);
                }
                UnregisterClassW(name.as_ptr(), instance);
                let _ = tx.send(Err("Cannot create visible desktop indicator."));
                return;
            }
            // Target-window PrintWindow excludes these windows independently of display affinity.
            SetWindowDisplayAffinity(frame_window, 0x11);
            SetWindowDisplayAffinity(banner, 0x11);
            let region = CreateRoundRectRgn(0, 0, WIDTH, HEIGHT, 18, 18);
            if region != 0 && SetWindowRgn(banner, region, 0) == 0 {
                DeleteObject(region);
            }
            let labels = texts(&locale);
            let button = CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(labels.cancel).as_ptr(),
                0x50000000,
                490,
                21,
                145,
                40,
                banner,
                1001,
                instance,
                std::ptr::null(),
            );
            if button == 0 {
                DestroyWindow(banner);
                DestroyWindow(frame_window);
                DeleteObject(font);
                DeleteObject(small);
                UnregisterClassW(name.as_ptr(), instance);
                let _ = tx.send(Err("Cannot create cancellation control."));
                return;
            }
            let _ = crate::user_input::cookie();
            let mouse_hook = SetWindowsHookExW(14, cancel_mouse_hook, instance, 0);
            if mouse_hook == 0 {
                DestroyWindow(banner);
                DestroyWindow(frame_window);
                DeleteObject(font);
                DeleteObject(small);
                UnregisterClassW(name.as_ptr(), instance);
                let _ = tx.send(Err("Cannot create non-interfering cancellation control."));
                return;
            }
            SendMessageW(button, 0x30, small as usize, 1);
            let detail = labels.select.to_string();
            UI.with(|state| {
                *state.borrow_mut() = Some(Ui {
                    frame_window,
                    banner,
                    font,
                    small_font: small,
                    labels,
                    last_target: 0,
                    detail,
                    ticks: 0,
                    foreground: 0,
                    frame: None,
                    mouse_hook,
                })
            });
            FRAME.store(frame_window, Ordering::SeqCst);
            BANNER.store(banner, Ordering::SeqCst);
            CANCEL_BUTTON.store(button, Ordering::SeqCst);
            SetTimer(banner, 1, 20, 0);
            RegisterHotKey(banner, 1, 0x4000, 27);
            UI.with(|state| {
                if let Some(ui) = state.borrow_mut().as_mut() {
                    refresh(ui, TARGET.load(Ordering::SeqCst));
                }
            });
            let _ = tx.send(Ok(banner));
            let mut message: Message = zeroed();
            while GetMessageW(&mut message, 0, 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            UnregisterClassW(name.as_ptr(), instance);
        });
        match rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(window)) => Ok(Self {
                window,
                thread: Some(thread),
            }),
            Ok(Err(message)) => {
                let _ = thread.join();
                Err(Error::new("INDICATOR_UNAVAILABLE", message))
            }
            Err(_) => Err(Error::new(
                "INDICATOR_UNAVAILABLE",
                "Desktop indicator startup timed out.",
            )),
        }
    }
}
impl Drop for Indicator {
    fn drop(&mut self) {
        unsafe {
            PostMessageW(self.window, 0x10, 0, 0);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_stays_outside_window_and_scales_at_high_dpi() {
        let screen = Rect {
            left: -1000,
            top: 0,
            right: 1000,
            bottom: 800,
        };
        let bounds = Rect {
            left: -400,
            top: 100,
            right: 400,
            bottom: 600,
        };
        let layout = frame_layout(bounds, screen, 192).unwrap();
        assert_eq!(layout.thickness, 20);
        assert_eq!(
            layout.rect,
            Rect {
                left: -420,
                top: 80,
                right: 420,
                bottom: 620
            }
        );
        let maximized = frame_layout(screen, screen, 96).unwrap();
        assert_eq!(maximized.rect, screen);
        assert_eq!(maximized.thickness, 10);
        let tiny = frame_layout(
            Rect {
                left: 0,
                top: 0,
                right: 3,
                bottom: 100,
            },
            screen,
            96,
        );
        assert!(tiny.is_none());
    }
    #[test]
    fn labels_available_in_supported_languages() {
        for locale in ["es", "en", "fr", "it"] {
            let labels = texts(locale);
            assert!(labels.active.starts_with("OmniDesktop Control"));
            assert!(!labels.cancel.is_empty());
        }
    }
    #[test]
    fn color_encoding() {
        assert_eq!(rgb(139, 92, 246), 0xf65c8b);
        assert_eq!(size_of::<WindowClass>(), 80);
    }
}
