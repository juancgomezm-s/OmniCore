//! Non-activating, click-through desktop control indicator.
//!
//! Four layered windows draw the frame, with a compact badge and pointer marker.
//! No window fills or tints the target's interior. All HWNDs belong to one GUI
//! thread and are destroyed on that thread when the owner is dropped.
use anyhow::{Context, Result, anyhow, bail};
use std::{
    cell::RefCell,
    ffi::c_void,
    mem::size_of,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

type Handle = *mut c_void;
type WndProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;

const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_NCHITTEST: u32 = 0x0084;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const WM_TIMER: u32 = 0x0113;
const WM_COMMAND_READY: u32 = 0x8001;
const WM_FOREGROUND_CHANGED: u32 = 0x8002;
const TIMER_ID: usize = 1;
const TIMER_MS: u32 = 100;
const ZORDER_TIMER_MS: u32 = 25;
const POINTER_TIMER_MS: u32 = 24;
const BORDER_DIP: i32 = 10;
const BADGE_W: i32 = 510;
const BADGE_H: i32 = 46;
const BADGE: usize = 4;
const POINTER: usize = 5;
const POINTER_SIZE: i32 = 32;
const POINTER_COLOR_KEY: u32 = 0x00FF00FF;
const SW_HIDE: i32 = 0;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SWP_NOOWNERZORDER: u32 = 0x0200;
const FINISH_VISIBLE: Duration = Duration::from_millis(1100);
const ACK_TIMEOUT: Duration = Duration::from_millis(1000);

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
struct CursorInfo {
    size: u32,
    flags: u32,
    cursor: Handle,
    position: Point,
}
#[repr(C)]
#[derive(Default)]
struct Message {
    hwnd: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: Point,
    private: u32,
}
#[repr(C)]
struct WindowClass {
    style: u32,
    procedure: Option<WndProc>,
    class_extra: i32,
    window_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu_name: *const u16,
    class_name: *const u16,
}
#[repr(C)]
#[derive(Default)]
struct PaintStruct {
    dc: Handle,
    erase: i32,
    paint: Rect,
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

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(class: *const WindowClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: Handle) -> i32;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        data: *mut c_void,
    ) -> Handle;
    fn DefWindowProcW(hwnd: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    fn DestroyWindow(hwnd: Handle) -> i32;
    fn SetWindowPos(
        hwnd: Handle,
        after: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    fn ShowWindow(hwnd: Handle, command: i32) -> i32;
    fn SetLayeredWindowAttributes(hwnd: Handle, color: u32, alpha: u8, flags: u32) -> i32;
    fn SetWindowLongPtrW(hwnd: Handle, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
    fn GetMessageW(message: *mut Message, hwnd: Handle, min: u32, max: u32) -> i32;
    fn PeekMessageW(message: *mut Message, hwnd: Handle, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(message: *const Message) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
    fn PostThreadMessageW(thread: u32, message: u32, wparam: usize, lparam: isize) -> i32;
    fn SetTimer(hwnd: Handle, id: usize, milliseconds: u32, callback: *const c_void) -> usize;
    fn KillTimer(hwnd: Handle, id: usize) -> i32;
    fn IsWindow(hwnd: Handle) -> i32;
    fn IsIconic(hwnd: Handle) -> i32;
    fn GetWindowRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn GetWindow(hwnd: Handle, command: u32) -> Handle;
    fn GetForegroundWindow() -> Handle;
    fn GetDpiForWindow(hwnd: Handle) -> u32;
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: Handle,
        callback: Option<unsafe extern "system" fn(Handle, u32, Handle, i32, i32, u32, u32)>,
        process: u32,
        thread: u32,
        flags: u32,
    ) -> Handle;
    fn UnhookWinEvent(hook: Handle) -> i32;
    fn GetCursorInfo(info: *mut CursorInfo) -> i32;
    fn MonitorFromPoint(point: Point, flags: u32) -> Handle;
    fn GetWindowTextW(hwnd: Handle, text: *mut u16, count: i32) -> i32;
    fn MonitorFromWindow(hwnd: Handle, flags: u32) -> Handle;
    fn GetMonitorInfoW(monitor: Handle, info: *mut MonitorInfo) -> i32;
    fn SetThreadDpiAwarenessContext(context: Handle) -> Handle;
    fn BeginPaint(hwnd: Handle, paint: *mut PaintStruct) -> Handle;
    fn EndPaint(hwnd: Handle, paint: *const PaintStruct) -> i32;
    fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn DrawTextW(dc: Handle, text: *mut u16, count: i32, rect: *mut Rect, flags: u32) -> i32;
    fn InvalidateRect(hwnd: Handle, rect: *const Rect, erase: i32) -> i32;
    fn UpdateWindow(hwnd: Handle) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetCurrentThreadId() -> u32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateSolidBrush(color: u32) -> Handle;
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
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> Handle;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
}
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(hwnd: Handle, attribute: u32, value: *mut c_void, bytes: u32) -> i32;
}

fn last_error(context: &str) -> anyhow::Error {
    anyhow!("{context}: {}", std::io::Error::last_os_error())
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

unsafe extern "system" fn foreground_changed(
    _hook: Handle,
    _event: u32,
    _window: Handle,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // The out-of-context notification is delivered on the indicator thread.
    // Reposition outside the callback to avoid reentrancy into the GUI.
    unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_FOREGROUND_CHANGED, 0, 0) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Window,
    Screen,
}

enum Job {
    Show {
        target: usize,
        scope: Scope,
        label: String,
        pointer: bool,
        deadline: Instant,
        reply: mpsc::Sender<Result<()>>,
    },
    Finish {
        label: String,
        reply: mpsc::Sender<Result<()>>,
    },
    Hide {
        reply: mpsc::Sender<Result<()>>,
    },
    Shutdown,
}

pub struct Indicator {
    sender: mpsc::Sender<Job>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}
impl Indicator {
    pub fn new() -> Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("desktop-indicator-ui".into())
            .spawn(move || {
                let thread_id = unsafe { GetCurrentThreadId() };
                let mut message = Message::default();
                unsafe {
                    PeekMessageW(&mut message, null_mut(), 0, 0, 0);
                }
                let mut gui = match Gui::new() {
                    Ok(gui) => gui,
                    Err(error) => {
                        let _ = ready_tx.send(Err(format!("{error:#}")));
                        return;
                    }
                };
                if ready_tx.send(Ok(thread_id)).is_err() {
                    return;
                }
                loop {
                    let read = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
                    if read <= 0 {
                        break;
                    }
                    let mut shutdown = false;
                    loop {
                        let job = match receiver.try_recv() {
                            Ok(job) => job,
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(mpsc::TryRecvError::Disconnected) => {
                                shutdown = true;
                                break;
                            }
                        };
                        match job {
                            Job::Show {
                                target,
                                scope,
                                label,
                                pointer,
                                deadline,
                                reply,
                            } => {
                                let result = if Instant::now() > deadline {
                                    Err(anyhow!(
                                        "indicator command expired before it could be displayed"
                                    ))
                                } else {
                                    gui.show(target, scope, label, pointer)
                                };
                                let _ = reply.send(result);
                            }
                            Job::Finish { label, reply } => {
                                let _ = reply.send(gui.finish(label));
                            }
                            Job::Hide { reply } => {
                                gui.hide();
                                let _ = reply.send(Ok(()));
                            }
                            Job::Shutdown => {
                                shutdown = true;
                                break;
                            }
                        }
                    }
                    if shutdown {
                        break;
                    }
                    if message.message == WM_TIMER {
                        if message.wparam == gui.pointer_timer {
                            gui.track_pointer();
                        } else if message.wparam == gui.zorder_timer {
                            gui.raise_if_covered();
                        } else if message.wparam == gui.timer {
                            gui.tick();
                        }
                    } else if message.message == WM_FOREGROUND_CHANGED {
                        gui.tick();
                    } else if message.message != WM_COMMAND_READY {
                        unsafe {
                            TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                    }
                }
            })
            .context("No se pudo iniciar el indicador.")?;
        let thread_id = ready_rx
            .recv_timeout(Duration::from_secs(3))
            .context("El indicador no se inició.")?
            .map_err(anyhow::Error::msg)?;
        Ok(Self {
            sender,
            thread_id,
            thread: Some(thread),
        })
    }
    fn send(&self, job: Job, reply: mpsc::Receiver<Result<()>>) -> Result<()> {
        self.sender
            .send(job)
            .map_err(|_| anyhow!("indicator GUI stopped"))?;
        if unsafe { PostThreadMessageW(self.thread_id, WM_COMMAND_READY, 0, 0) } == 0 {
            return Err(last_error("wake indicator GUI"));
        }
        reply
            .recv_timeout(ACK_TIMEOUT)
            .context("Se agotó el tiempo de respuesta del indicador.")?
    }
    /// Returns only after the frame and badge have been positioned and painted.
    pub fn show(&self, hwnd: usize, scope: Scope, label: &str, pointer: bool) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        self.send(
            Job::Show {
                target: hwnd,
                scope,
                label: label.chars().take(180).collect(),
                pointer,
                deadline: Instant::now() + Duration::from_millis(900),
                reply: tx,
            },
            rx,
        )
    }
    /// Retains the completion label briefly, then the timer hides all overlays.
    pub fn finish(&self, label: &str) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        self.send(
            Job::Finish {
                label: label.chars().take(180).collect(),
                reply: tx,
            },
            rx,
        )
    }
    pub fn hide(&self) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        self.send(Job::Hide { reply: tx }, rx)
    }
}
impl Drop for Indicator {
    fn drop(&mut self) {
        let _ = self.sender.send(Job::Shutdown);
        unsafe {
            PostThreadMessageW(self.thread_id, WM_COMMAND_READY, 0, 0);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct PaintData {
    text: String,
    detail: String,
    frame_brush: usize,
    badge_brush: usize,
    transparent_brush: usize,
    font: usize,
}
thread_local! { static PAINT_DATA: RefCell<Option<PaintData>> = const { RefCell::new(None) }; }

unsafe extern "system" fn window_proc(
    hwnd: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match message {
        WM_NCHITTEST => -1, // HTTRANSPARENT; layered WS_EX_TRANSPARENT also skips hit testing.
        WM_MOUSEACTIVATE => 3, // MA_NOACTIVATE.
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut paint = PaintStruct::default();
            let dc = unsafe { BeginPaint(hwnd, &mut paint) };
            if !dc.is_null() {
                PAINT_DATA.with(|cell| {
                    let Ok(data) = cell.try_borrow() else {
                        return;
                    };
                    let Some(data) = data.as_ref() else {
                        return;
                    };
                    let kind = unsafe { GetWindowLongPtrW(hwnd, -21) } as usize;
                    let mut rect = Rect::default();
                    unsafe {
                        GetClientRect(hwnd, &mut rect);
                        if kind == POINTER {
                            paint_robot(dc, &rect, data);
                            return;
                        }
                        if kind == BADGE {
                            FillRect(dc, &rect, data.badge_brush as Handle);
                            SetBkMode(dc, 1);
                            SetTextColor(dc, 0x00FFFFFF);
                            let previous = SelectObject(dc, data.font as Handle);
                            rect.left += 7;
                            rect.right -= 7;
                            let middle = (rect.top + rect.bottom) / 2;
                            for (line, top, bottom) in [
                                (&data.text, rect.top, middle),
                                (&data.detail, middle, rect.bottom),
                            ] {
                                let mut text = wide(line);
                                let mut line_rect = Rect {
                                    top,
                                    bottom,
                                    ..rect
                                };
                                DrawTextW(
                                    dc,
                                    text.as_mut_ptr(),
                                    (text.len() - 1) as i32,
                                    &mut line_rect,
                                    0x0020 | 0x0004 | 0x8000 | 0x0800 | 0x0001,
                                ); // SINGLELINE, VCENTER, ELLIPSIS, NOPREFIX, CENTER.
                            }
                            if !previous.is_null() {
                                SelectObject(dc, previous);
                            }
                        } else {
                            // Outline the bright stripe on both sides so it
                            // remains distinguishable against any background.
                            if kind < 2 && rect.bottom > 2 {
                                FillRect(dc, &rect, data.badge_brush as Handle);
                                rect.top += 1;
                                rect.bottom -= 1;
                            } else if kind >= 2 && rect.right > 2 {
                                FillRect(dc, &rect, data.badge_brush as Handle);
                                rect.left += 1;
                                rect.right -= 1;
                            }
                            FillRect(dc, &rect, data.frame_brush as Handle);
                        }
                    }
                });
            }
            unsafe {
                EndPaint(hwnd, &paint);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn paint_robot(dc: Handle, rect: &Rect, data: &PaintData) {
    let outline = data.badge_brush as Handle;
    let face = data.frame_brush as Handle;
    unsafe { FillRect(dc, rect, data.transparent_brush as Handle) };
    for (brush, pieces) in [
        (
            outline,
            &[(12, 0, 20, 10), (4, 7, 28, 30), (1, 13, 31, 24)][..],
        ),
        (face, &[(14, 2, 18, 6), (6, 9, 26, 28)][..]),
        (
            outline,
            &[(9, 13, 13, 18), (19, 13, 23, 18), (11, 22, 21, 24)][..],
        ),
    ] {
        for &(left, top, right, bottom) in pieces {
            unsafe {
                FillRect(
                    dc,
                    &Rect {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    brush,
                )
            };
        }
    }
}

struct Active {
    target: usize,
    scope: Scope,
    label: String,
    hide_at: Option<Instant>,
}
struct Gui {
    windows: [Handle; 6],
    class_name: Vec<u16>,
    instance: Handle,
    registered: bool,
    timer: usize,
    pointer_timer: usize,
    zorder_timer: usize,
    foreground_hook: Handle,
    pointer_position: Option<Point>,
    frame_brush: Handle,
    badge_brush: Handle,
    transparent_brush: Handle,
    font: Handle,
    font_dpi: i32,
    previous_dpi: Handle,
    active: Option<Active>,
}
static CLASS_SEQUENCE: AtomicU32 = AtomicU32::new(1);

impl Gui {
    fn new() -> Result<Self> {
        let mut gui = Self {
            windows: [null_mut(); 6],
            class_name: wide(&format!(
                "OmniDesktopControlIndicator_{}_{}",
                unsafe { GetCurrentThreadId() },
                CLASS_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            )),
            instance: unsafe { GetModuleHandleW(null()) },
            registered: false,
            timer: 0,
            pointer_timer: 0,
            zorder_timer: 0,
            foreground_hook: null_mut(),
            pointer_position: None,
            frame_brush: null_mut(),
            badge_brush: null_mut(),
            transparent_brush: null_mut(),
            font: null_mut(),
            font_dpi: 96,
            previous_dpi: null_mut(),
            active: None,
        };
        gui.previous_dpi = unsafe { SetThreadDpiAwarenessContext((-4isize) as Handle) };
        if gui.previous_dpi.is_null() {
            return Err(last_error("indicator DPI awareness"));
        }
        gui.frame_brush = unsafe { CreateSolidBrush(0x00FFF445) };
        gui.badge_brush = unsafe { CreateSolidBrush(0x00251607) };
        gui.transparent_brush = unsafe { CreateSolidBrush(POINTER_COLOR_KEY) };
        gui.font = unsafe {
            CreateFontW(
                -14,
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
            )
        };
        if [
            gui.frame_brush,
            gui.badge_brush,
            gui.transparent_brush,
            gui.font,
        ]
        .into_iter()
        .any(|handle| handle.is_null())
        {
            return Err(last_error("indicator GDI resources"));
        }
        PAINT_DATA.with(|data| {
            *data.borrow_mut() = Some(PaintData {
                text: String::new(),
                detail: String::new(),
                frame_brush: gui.frame_brush as usize,
                badge_brush: gui.badge_brush as usize,
                transparent_brush: gui.transparent_brush as usize,
                font: gui.font as usize,
            })
        });
        let class = WindowClass {
            style: 0,
            procedure: Some(window_proc),
            class_extra: 0,
            window_extra: 0,
            instance: gui.instance,
            icon: null_mut(),
            cursor: null_mut(),
            background: null_mut(),
            menu_name: null(),
            class_name: gui.class_name.as_ptr(),
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err(last_error("register indicator window class"));
        }
        gui.registered = true;
        for (index, hwnd) in gui.windows.iter_mut().enumerate() {
            *hwnd = unsafe {
                CreateWindowExW(
                    0x08000000 | 0x00080000 | 0x00000020 | 0x00000080 | 0x00000008,
                    gui.class_name.as_ptr(),
                    wide("").as_ptr(),
                    0x80000000,
                    0,
                    0,
                    1,
                    1,
                    null_mut(),
                    null_mut(),
                    gui.instance,
                    null_mut(),
                )
            };
            if hwnd.is_null() {
                return Err(last_error("create indicator overlay"));
            }
            unsafe {
                SetWindowLongPtrW(*hwnd, -21, index as isize);
            }
            let (key, alpha, flags) = if index == POINTER {
                (POINTER_COLOR_KEY, 245, 3)
            } else {
                (0, 238, 2)
            };
            if unsafe { SetLayeredWindowAttributes(*hwnd, key, alpha, flags) } == 0 {
                return Err(last_error("indicator transparency"));
            }
        }
        gui.timer = unsafe { SetTimer(null_mut(), TIMER_ID, TIMER_MS, null()) };
        if gui.timer == 0 {
            return Err(last_error("indicator refresh timer"));
        }
        // The periodic layout is also a fallback for other topmost windows
        // changing z-order without changing foreground.
        gui.foreground_hook =
            unsafe { SetWinEventHook(3, 3, null_mut(), Some(foreground_changed), 0, 0, 0) };
        Ok(gui)
    }
    fn show(&mut self, target: usize, scope: Scope, label: String, pointer: bool) -> Result<()> {
        if target == 0 || target > isize::MAX as usize {
            bail!("El HWND del indicador es inválido.");
        }
        if unsafe { IsWindow(target as Handle) } == 0 || unsafe { IsIconic(target as Handle) } != 0
        {
            self.hide();
            bail!("La ventana del indicador está minimizada o no está disponible.");
        }
        self.stop_pointer();
        self.active = Some(Active {
            target,
            scope,
            label,
            hide_at: None,
        });
        if let Err(error) = self.layout() {
            self.hide();
            return Err(error);
        }
        if self.zorder_timer == 0 {
            self.zorder_timer = unsafe { SetTimer(null_mut(), 0, ZORDER_TIMER_MS, null()) };
        }
        if pointer {
            self.pointer_timer = unsafe { SetTimer(null_mut(), 0, POINTER_TIMER_MS, null()) };
            if self.pointer_timer != 0 {
                self.track_pointer();
            }
        }
        Ok(())
    }
    fn finish(&mut self, label: String) -> Result<()> {
        self.stop_pointer();
        if let Some(active) = self.active.as_mut() {
            active.label = label;
            active.hide_at = Some(Instant::now() + FINISH_VISIBLE);
            if let Err(error) = self.layout() {
                self.hide();
                return Err(error);
            }
        }
        Ok(())
    }
    fn hide(&mut self) {
        self.stop_pointer();
        self.stop_zorder_timer();
        self.active = None;
        for &hwnd in &self.windows[..=BADGE] {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
    fn stop_zorder_timer(&mut self) {
        if self.zorder_timer != 0 {
            unsafe { KillTimer(null_mut(), self.zorder_timer) };
            self.zorder_timer = 0;
        }
    }
    fn raise_if_covered(&mut self) {
        let Some(active) = &self.active else {
            return;
        };
        let target = active.target as Handle;
        let foreground = unsafe { GetForegroundWindow() };
        // GW_HWNDPREV walks toward the top of the z-order. Normally the
        // badge is already first, so this check does not repaint anything.
        let mut above = unsafe { GetWindow(self.windows[BADGE], 3) };
        for _ in 0..16 {
            if above.is_null() {
                break;
            }
            if above == target || above == foreground {
                self.tick();
                break;
            }
            above = unsafe { GetWindow(above, 3) };
        }
    }
    fn hide_pointer(&mut self) {
        if self.pointer_position.take().is_some() {
            unsafe { ShowWindow(self.windows[POINTER], SW_HIDE) };
        }
    }
    fn stop_pointer(&mut self) {
        if self.pointer_timer != 0 {
            unsafe { KillTimer(null_mut(), self.pointer_timer) };
            self.pointer_timer = 0;
        }
        self.hide_pointer();
    }
    fn track_pointer(&mut self) {
        let Some(active) = &self.active else { return };
        let mut cursor = CursorInfo {
            size: size_of::<CursorInfo>() as u32,
            flags: 0,
            cursor: null_mut(),
            position: Point::default(),
        };
        let target = active.target as isize;
        if unsafe { GetCursorInfo(&mut cursor) } == 0
            || cursor.flags != 1
            || !desktop_engine::windowing::focus_matches(target, true)
            || !desktop_engine::windowing::point_matches(
                target,
                cursor.position.x,
                cursor.position.y,
                true,
            )
        {
            self.hide_pointer();
            return;
        }
        let mut monitor = MonitorInfo {
            size: size_of::<MonitorInfo>() as u32,
            ..Default::default()
        };
        let handle = unsafe { MonitorFromPoint(cursor.position, 0) };
        if handle.is_null() || unsafe { GetMonitorInfoW(handle, &mut monitor) } == 0 {
            self.hide_pointer();
            return;
        }
        let Point { x, y } = cursor.position;
        let marker = Point {
            x: if x + 16 + POINTER_SIZE <= monitor.monitor.right {
                x + 16
            } else {
                x - 8 - POINTER_SIZE
            },
            y: if y + 18 + POINTER_SIZE <= monitor.monitor.bottom {
                y + 18
            } else {
                y - 8 - POINTER_SIZE
            },
        };
        if self.pointer_position != Some(marker) {
            let hwnd = self.windows[POINTER];
            if position(hwnd, marker.x, marker.y, POINTER_SIZE, POINTER_SIZE).is_ok() {
                self.pointer_position = Some(marker);
                unsafe { UpdateWindow(hwnd) };
                // The robot must not cover the activity notice.
                unsafe {
                    SetWindowPos(
                        self.windows[BADGE],
                        (-1isize) as Handle,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOOWNERZORDER | 0x0001 | 0x0002,
                    );
                }
            } else {
                self.hide_pointer();
            }
        }
    }
    fn tick(&mut self) {
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.hide_at.is_some_and(|time| Instant::now() >= time))
            || (self.active.is_some() && self.layout().is_err())
        {
            self.hide();
        }
    }
    fn layout(&mut self) -> Result<()> {
        let Some(active) = self.active.as_ref() else {
            return Ok(());
        };
        let target = active.target as Handle;
        let visible = unsafe { IsWindow(target) } != 0 && unsafe { IsIconic(target) } == 0;
        let mut monitor = MonitorInfo {
            size: size_of::<MonitorInfo>() as u32,
            ..Default::default()
        };
        let monitor_handle = unsafe {
            if IsWindow(target) != 0 {
                MonitorFromWindow(target, 2)
            } else {
                MonitorFromPoint(Point { x: 0, y: 0 }, 1)
            }
        };
        if monitor_handle.is_null() || unsafe { GetMonitorInfoW(monitor_handle, &mut monitor) } == 0
        {
            return Err(last_error("indicator monitor bounds"));
        }
        let dpi = unsafe { GetDpiForWindow(target) }.max(96) as i32;
        if self.font_dpi != dpi {
            let font = unsafe {
                CreateFontW(
                    -((14 * dpi + 48) / 96),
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
                )
            };
            if !font.is_null() {
                unsafe { DeleteObject(self.font) };
                self.font = font;
                self.font_dpi = dpi;
                PAINT_DATA.with(|data| {
                    if let Some(data) = data.borrow_mut().as_mut() {
                        data.font = font as usize;
                    }
                });
            }
        }
        if visible || active.scope == Scope::Screen {
            let bounds = match active.scope {
                Scope::Screen => monitor.monitor,
                Scope::Window => {
                    let mut rect = Rect::default();
                    let result = unsafe {
                        DwmGetWindowAttribute(
                            target,
                            9,
                            (&mut rect as *mut Rect).cast(),
                            size_of::<Rect>() as u32,
                        )
                    };
                    if result < 0 && unsafe { GetWindowRect(target, &mut rect) } == 0 {
                        return Err(last_error("indicator window bounds"));
                    }
                    rect
                }
            };
            let width = bounds
                .right
                .checked_sub(bounds.left)
                .context("indicator width overflow")?;
            let height = bounds
                .bottom
                .checked_sub(bounds.top)
                .context("indicator height overflow")?;
            if width < 4 || height < 4 || width > 100_000 || height > 100_000 {
                bail!("La geometría de la ventana del indicador es inválida.");
            }
            let border = ((BORDER_DIP * dpi + 48) / 96)
                .min((width - 1) / 2)
                .min((height - 1) / 2);
            // Keep the outside frame when there is room. Draw each clipped
            // edge inside the target, including on a maximized window.
            let left = if bounds.left - border >= monitor.monitor.left {
                bounds.left - border
            } else {
                bounds.left
            };
            let top = if bounds.top - border >= monitor.monitor.top {
                bounds.top - border
            } else {
                bounds.top
            };
            let right = if bounds.right + border <= monitor.monitor.right {
                bounds.right + border
            } else {
                bounds.right
            };
            let bottom = if bounds.bottom + border <= monitor.monitor.bottom {
                bounds.bottom + border
            } else {
                bounds.bottom
            };
            let edges = [
                (left, top, right - left, border),
                (left, bottom - border, right - left, border),
                (left, top + border, border, bottom - top - 2 * border),
                (
                    right - border,
                    top + border,
                    border,
                    bottom - top - 2 * border,
                ),
            ];
            for (index, &(x, y, width, height)) in edges.iter().enumerate() {
                position(self.windows[index], x, y, width, height)?;
            }
        } else {
            for &hwnd in &self.windows[..BADGE] {
                unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
        }
        let mut title = [0u16; 128];
        let title_length = unsafe { GetWindowTextW(target, title.as_mut_ptr(), title.len() as i32) }
            .max(0) as usize;
        let title = String::from_utf16_lossy(&title[..title_length.min(title.len())]);
        let identity = if active.scope == Scope::Screen {
            "Pantalla".to_owned()
        } else if title.is_empty() {
            format!("Ventana {:x}", active.target)
        } else {
            title
        };
        let detail = format!("{} · {}", active.label, identity);
        let caption = if active.hide_at.is_some() {
            "OmniDesktop Control"
        } else {
            "OmniDesktop Control está usando el equipo  ·  Esc para cancelar"
        };
        PAINT_DATA.with(|data| {
            if let Some(data) = data.borrow_mut().as_mut() {
                data.text = caption.to_owned();
                data.detail = detail;
            }
        });
        let monitor_width = monitor.monitor.right - monitor.monitor.left;
        let monitor_height = monitor.monitor.bottom - monitor.monitor.top;
        let badge_width = ((BADGE_W * dpi + 48) / 96).min(monitor_width - 8).max(1);
        let badge_height = ((BADGE_H * dpi + 48) / 96).min(monitor_height - 8).max(1);
        let badge_x = monitor.monitor.left + (monitor_width - badge_width) / 2;
        let badge_y =
            monitor.monitor.top + ((8 * dpi + 48) / 96).min((monitor_height - badge_height).max(0));
        position(
            self.windows[BADGE],
            badge_x,
            badge_y,
            badge_width,
            badge_height,
        )?;
        // Force WM_PAINT synchronously before acknowledging show/finish. This
        // does not activate any overlay or redirect the user's input focus.
        for &hwnd in &self.windows[..=BADGE] {
            unsafe {
                InvalidateRect(hwnd, null(), 0);
                UpdateWindow(hwnd);
            }
        }
        Ok(())
    }
}
fn position(hwnd: Handle, x: i32, y: i32, width: i32, height: i32) -> Result<()> {
    if unsafe {
        SetWindowPos(
            hwnd,
            (-1isize) as Handle,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
        )
    } == 0
    {
        return Err(last_error("position indicator overlay"));
    }
    Ok(())
}
impl Drop for Gui {
    fn drop(&mut self) {
        self.stop_pointer();
        self.stop_zorder_timer();
        if !self.foreground_hook.is_null() {
            unsafe { UnhookWinEvent(self.foreground_hook) };
        }
        if self.timer != 0 {
            unsafe {
                KillTimer(null_mut(), self.timer);
            }
        }
        for &hwnd in &self.windows {
            if !hwnd.is_null() {
                unsafe {
                    DestroyWindow(hwnd);
                }
            }
        }
        PAINT_DATA.with(|data| *data.borrow_mut() = None);
        if self.registered {
            unsafe {
                UnregisterClassW(self.class_name.as_ptr(), self.instance);
            }
        }
        for object in [
            self.frame_brush,
            self.badge_brush,
            self.transparent_brush,
            self.font,
        ] {
            if !object.is_null() {
                unsafe {
                    DeleteObject(object);
                }
            }
        }
        if !self.previous_dpi.is_null() {
            unsafe {
                SetThreadDpiAwarenessContext(self.previous_dpi);
            }
        }
    }
}
