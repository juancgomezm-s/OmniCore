use crate::{
    native::*,
    server::{Error, Result},
};
use serde_json::{Value, json};
use std::{mem::size_of, time::Duration};
#[repr(C)]
#[derive(Clone, Copy)]
struct Mouse {
    x: i32,
    y: i32,
    data: u32,
    flags: u32,
    time: u32,
    extra: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Key {
    vk: u16,
    scan: u16,
    flags: u32,
    time: u32,
    extra: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
union Data {
    mouse: Mouse,
    key: Key,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Input {
    kind: u32,
    data: Data,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn SendInput(n: u32, inputs: *const Input, size: i32) -> u32;
    fn GetSystemMetrics(n: i32) -> i32;
}
fn key(vk: u16, scan: u16, flags: u32) -> Input {
    Input {
        kind: 1,
        data: Data {
            key: Key {
                vk,
                scan,
                flags,
                time: 0,
                extra: crate::user_input::cookie(),
            },
        },
    }
}
fn mouse(flags: u32, data: u32) -> Input {
    Input {
        kind: 0,
        data: Data {
            mouse: Mouse {
                x: 0,
                y: 0,
                data,
                flags,
                time: 0,
                extra: crate::user_input::cookie(),
            },
        },
    }
}
/// One pixel aside and back, and the release of an unassigned key. Windows does
/// not deliver a null movement to the hooks; no application reacts to these.
pub(crate) fn probe_observer() -> bool {
    use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut at = POINT::default();
    if unsafe { GetCursorPos(&mut at) }.is_err() {
        return false;
    }
    let aside = movement((at.x + 1, at.y)).or_else(|_| movement((at.x - 1, at.y)));
    let (Ok(aside), Ok(back)) = (aside, movement((at.x, at.y))) else {
        return false;
    };
    let items = [aside, back, key(0xe8, 0, 2)];
    let size = size_of::<Input>() as i32;
    unsafe { SendInput(items.len() as u32, items.as_ptr(), size) == items.len() as u32 }
}
/// A null movement: it changes nothing and reaches no application.
pub(crate) fn claim_last_input() -> bool {
    let item = mouse(1, 0);
    unsafe { SendInput(1, &item, size_of::<Input>() as i32) == 1 }
}
fn movement(p: (i32, i32)) -> Result<Input> {
    unsafe {
        let (l, t, w, h) = (
            GetSystemMetrics(76),
            GetSystemMetrics(77),
            GetSystemMetrics(78),
            GetSystemMetrics(79),
        );
        if w <= 0 || h <= 0 || p.0 < l || p.1 < t || p.0 >= l + w || p.1 >= t + h {
            return Err(Error::new(
                "POINT_OUTSIDE_DESKTOP",
                "El punto queda fuera del escritorio virtual.",
            ));
        }
        Ok(Input {
            kind: 0,
            data: Data {
                mouse: Mouse {
                    x: (((p.0 - l) as f64) * 65535.0 / (w - 1).max(1) as f64).round() as i32,
                    y: (((p.1 - t) as f64) * 65535.0 / (h - 1).max(1) as f64).round() as i32,
                    data: 0,
                    flags: 0xc001,
                    time: 0,
                    extra: crate::user_input::cookie(),
                },
            },
        })
    }
}
struct Session {
    hwnd: Handle,
    held: Vec<(u32, u16, u16, u32, Input)>,
    sent: u32,
    mouse_guard: bool,
    owned_popups: bool,
    require_menu: bool,
}
impl Session {
    fn check(&self, p: Option<(i32, i32)>) -> Result<()> {
        crate::indicator::check()?;
        if self.require_menu && crate::windowing::gui(self.hwnd)["menu_mode"] != true {
            return Err(Error::new(
                "MENU_NOT_ACTIVE",
                "El menú se cerró antes de enviar la siguiente tecla.",
            ));
        }
        unsafe {
            if GetAsyncKeyState(27) < 0 {
                if crate::user_input::guarded() {
                    crate::user_input::interrupt();
                } else {
                    crate::indicator::cancel();
                }
                return Err(Error::new(
                    "CANCELLED",
                    "Se canceló la entrada al pulsar Escape.",
                ));
            }
            if IsWindow(self.hwnd) == 0
                || !crate::windowing::focus_matches(self.hwnd, self.owned_popups)
            {
                return Err(Error::new(
                    "FOCUS_LOST",
                    "Target must remain the foreground window.",
                ));
            }
            if let Some((x, y)) = p
                && !crate::windowing::point_matches(self.hwnd, x, y, self.owned_popups)
            {
                return Err(Error::new(
                    "POINT_NOT_TARGET",
                    "El punto pertenece a otra ventana.",
                ));
            }
            for vk in [16, 17, 18, 160, 161, 162, 163, 164, 165, 91, 92] {
                let owned = self.held.iter().any(|a| {
                    a.0 == 1
                        && (a.1 as i32 == vk
                            || match a.1 {
                                16 => [160, 161].contains(&vk),
                                17 => [162, 163].contains(&vk),
                                18 => [164, 165].contains(&vk),
                                _ => false,
                            })
                });
                if !owned && GetAsyncKeyState(vk) < 0 {
                    return Err(Error::new(
                        "INPUT_BUSY",
                        "Suelta las teclas modificadoras físicas.",
                    ));
                }
            }
            if self.mouse_guard {
                for (vk, down) in [(1, 2), (2, 8), (4, 32), (5, 0), (6, 0)] {
                    if GetAsyncKeyState(vk) < 0
                        && !self.held.iter().any(|a| a.0 == 0 && a.3 == down)
                    {
                        return Err(Error::new(
                            "INPUT_BUSY",
                            "Suelta los botones físicos del ratón.",
                        ));
                    }
                }
            }
            Ok(())
        }
    }
    fn record(&mut self, i: Input) {
        unsafe {
            if i.kind == 1 {
                let k = i.data.key;
                let token = (1, k.vk, k.scan, k.flags & !2);
                self.held.retain(|a| (a.0, a.1, a.2, a.3) != token);
                if k.flags & 2 == 0 {
                    self.held
                        .push((1, k.vk, k.scan, k.flags, key(k.vk, k.scan, k.flags | 2)))
                }
            } else {
                let m = i.data.mouse;
                for (d, u) in [(2, 4), (8, 16), (32, 64)] {
                    if m.flags & u != 0 {
                        self.held.retain(|a| !(a.0 == 0 && a.3 == d))
                    }
                    if m.flags & d != 0 {
                        self.held.push((0, 0, 0, d, mouse(u, 0)))
                    }
                }
            }
        }
    }
    /// Somebody may be holding a mouse button elsewhere: let them finish.
    fn wait_for_buttons(&self) -> Result<()> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while self.mouse_guard
            && self.held.is_empty()
            && [1, 2, 4, 5, 6]
                .iter()
                .any(|vk| unsafe { GetAsyncKeyState(*vk) } < 0)
            && std::time::Instant::now() < deadline
        {
            crate::operation::sleep(Duration::from_millis(10))?;
        }
        Ok(())
    }
    fn send(&mut self, items: &[Input], p: Option<(i32, i32)>) -> Result<()> {
        // Clicks and wheel events, which only count at the verified point.
        let aimed = items
            .iter()
            .filter(|i| i.kind == 0 && unsafe { i.data.mouse.flags } & 0x18aa != 0)
            .count() as u64;
        let moves = items
            .first()
            .is_some_and(|i| i.kind == 0 && unsafe { i.data.mouse.flags } & 1 != 0);
        let mut attempts = 0;
        loop {
            self.wait_for_buttons()?;
            self.check(p)?;
            let discarded = crate::user_input::discarded();
            let n = unsafe {
                SendInput(
                    items.len() as u32,
                    items.as_ptr(),
                    size_of::<Input>() as i32,
                )
            };
            for i in &items[..n as usize] {
                self.record(*i)
            }
            self.sent += n;
            if n as usize != items.len() {
                return Err(Error::new(
                    "INPUT_BLOCKED",
                    "Windows rechazó parte de la entrada.",
                ));
            }
            let missed = crate::user_input::discarded() - discarded;
            if missed == 0 {
                return Ok(());
            }
            // Nothing of this batch reached the application: aim again.
            attempts += 1;
            if missed < aimed || !moves || attempts == 5 {
                return Err(Error::new(
                    "POINTER_CHANGED",
                    "El puntero se apartó del punto verificado.",
                )
                .context(json!({"action_started":missed < aimed})));
            }
        }
    }
    fn cleanup(&mut self) -> Result<()> {
        let items: Vec<_> = self.held.iter().rev().map(|a| a.4).collect();
        if items.is_empty() {
            return Ok(());
        }
        let n = unsafe {
            SendInput(
                items.len() as u32,
                items.as_ptr(),
                size_of::<Input>() as i32,
            )
        };
        for i in &items[..n as usize] {
            self.record(*i)
        }
        if n as usize != items.len() {
            return Err(Error::new(
                "INPUT_CLEANUP_FAILED",
                "Windows rechazó la liberación de las teclas o botones. Suéltalos manualmente.",
            ));
        }
        Ok(())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}
fn chord(s: &str) -> Result<Vec<Input>> {
    let mut mods = Vec::new();
    let mut base = None;
    for token in s.split('+').map(|x| x.trim().to_ascii_lowercase()) {
        let m = match token.as_str() {
            "ctrl" | "control" | "control_l" | "control_r" => Some(17),
            "shift" | "shift_l" | "shift_r" => Some(16),
            "alt" | "alt_l" | "alt_r" => Some(18),
            _ => None,
        };
        if let Some(m) = m {
            if mods.contains(&m) {
                return Err(Error::new(
                    "INVALID_PARAMS",
                    "Hay una tecla modificadora repetida.",
                ));
            }
            mods.push(m)
        } else if base.replace(token).is_some() {
            return Err(Error::new("INVALID_PARAMS", "Indica una sola tecla base."));
        }
    }
    let b = base.ok_or_else(|| Error::new("INVALID_PARAMS", "Falta la tecla base."))?;
    if ["escape", "esc"].contains(&b.as_str()) {
        return Err(Error::new(
            "RESERVED_CANCEL_KEY",
            "Escape está reservado para cancelar.",
        ));
    }
    let vk = crate::input_compat::virtual_key(&b)
        .map_err(|e| Error::new("KEY_NOT_SUPPORTED", &e.to_string()))?;
    if [0x5b, 0x5c].contains(&vk) {
        return Err(Error::new(
            "SYSTEM_CHORD_NOT_SUPPORTED",
            "Las teclas de Windows están reservadas.",
        ));
    }
    let f = crate::input_compat::extended_key(vk);
    if mods.contains(&18) && [9, 27, 32, 0x73].contains(&vk)
        || mods.contains(&17) && vk == 27
        || mods.contains(&17) && mods.contains(&18) && vk == 46
    {
        return Err(Error::new(
            "SYSTEM_CHORD_NOT_SUPPORTED",
            "El atajo de administración de ventanas está reservado.",
        ));
    }
    let mut items: Vec<_> = mods.iter().map(|m| key(*m, 0, 0)).collect();
    items.extend([key(vk, 0, f), key(vk, 0, f | 2)]);
    items.extend(mods.iter().rev().map(|m| key(*m, 0, 2)));
    Ok(items)
}
fn sequence(p: &Value) -> Result<(Vec<Vec<Input>>, usize, u64)> {
    let keys: Vec<String> = if let Some(items) = p["keys"].as_array() {
        items
            .iter()
            .map(|v| {
                v.as_str().map(str::to_owned).ok_or_else(|| {
                    Error::new("INVALID_PARAMS", "keys debe contener valores de texto.")
                })
            })
            .collect::<Result<_>>()?
    } else {
        vec![p["key"].as_str().unwrap_or("").to_string()]
    };
    let repeat = crate::server::integer(p, "repeat", 1, 1, 100)? as usize;
    let delay = crate::server::integer(p, "delay_ms", 50, 0, 1000)?;
    if keys.is_empty()
        || keys.len() * repeat > 256
        || (keys.len() * repeat).saturating_sub(1) * (delay as usize) > 30000
    {
        return Err(Error::new(
            "INVALID_PARAMS",
            "Se admiten hasta 256 teclas por secuencia.",
        ));
    }
    let chords = keys.iter().map(|k| chord(k)).collect::<Result<Vec<_>>>()?;
    Ok((chords, repeat, delay as u64))
}
pub fn validate_sequence(p: &Value) -> Result<()> {
    sequence(p).map(|_| ())
}

pub enum TaskSwitcherAction {
    Open,
    Dismiss,
    Select(i32, i32),
    ConfirmFocusedCard,
}

pub fn task_switcher_input(hwnd: Handle, action: TaskSwitcherAction) -> Result<()> {
    let mut session = Session {
        hwnd,
        held: Vec::new(),
        sent: 0,
        mouse_guard: true,
        owned_popups: false,
        require_menu: false,
    };
    let result = match action {
        TaskSwitcherAction::Open => {
            let opened = session.send(
                &[key(17, 0, 0), key(18, 0, 0), key(9, 0, 0), key(9, 0, 2)],
                None,
            );
            if opened.is_ok() {
                // The shell may still be handling Tab when it checks the modifiers.
                crate::operation::sleep(Duration::from_millis(100))?;
            }
            opened
        }
        TaskSwitcherAction::Dismiss => session.send(&[key(27, 0, 0), key(27, 0, 2)], None),
        TaskSwitcherAction::ConfirmFocusedCard => {
            session.send(&[key(13, 0, 0), key(13, 0, 2)], None)
        }
        TaskSwitcherAction::Select(x, y) => {
            use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
            session.send(&[movement((x, y))?], Some((x, y)))?;
            let deadline = std::time::Instant::now() + Duration::from_millis(150);
            loop {
                session.check(Some((x, y)))?;
                let mut actual = POINT::default();
                unsafe { GetCursorPos(&mut actual) }.map_err(|_| {
                    Error::new(
                        "POINT_NOT_TARGET",
                        "No se pudo comprobar el puntero del selector.",
                    )
                })?;
                if actual.x.abs_diff(x) <= 1 && actual.y.abs_diff(y) <= 1 {
                    break session
                        .send(&[movement((x, y))?, mouse(2, 0), mouse(4, 0)], Some((x, y)));
                }
                if std::time::Instant::now() >= deadline {
                    break Err(Error::new(
                        "POINT_NOT_TARGET",
                        "El puntero no llegó a la tarjeta del selector.",
                    )
                    .context(json!({"requested_point":{"x":x,"y":y},
                        "pointer":{"x":actual.x,"y":actual.y}})));
                }
                crate::operation::sleep(Duration::from_millis(10))?;
            }
        }
    };
    session.cleanup()?;
    result
}

pub fn perform(hwnd: Handle, method: &str, p: &Value, points: &[(i32, i32)]) -> Result<Value> {
    let mut s = Session {
        hwnd,
        held: Vec::new(),
        sent: 0,
        mouse_guard: matches!(method, "click" | "drag" | "scroll"),
        owned_popups: p["allow_owned_popups"] == true,
        require_menu: p["require_menu"] == true,
    };
    let result = (|| {
        s.wait_for_buttons()?;
        // A click elsewhere would move the focus, or the pointer, half way.
        let _pointer = crate::user_input::hold_pointer();
        s.check(None)?;
        match method {
            "type_text" => {
                let text = p["text"]
                    .as_str()
                    .filter(|t| t.chars().count() <= 4096 && !t.chars().any(|c| (c as u32) < 32))
                    .ok_or_else(|| {
                        Error::new(
                            "INVALID_PARAMS",
                            "text must be at most 4096 printable characters.",
                        )
                    })?;
                let units: Vec<_> = text.encode_utf16().collect();
                for batch in units.chunks(16) {
                    let items: Vec<_> = batch
                        .iter()
                        .flat_map(|u| [key(0, *u, 4), key(0, *u, 6)])
                        .collect();
                    s.send(&items, None)?;
                }
            }
            "press_key" => {
                let (chords, repeat, delay) = sequence(p)?;
                for round in 0..repeat {
                    for (i, keys) in chords.iter().enumerate() {
                        s.send(keys, None)?;
                        if round + 1 < repeat || i + 1 < chords.len() {
                            crate::operation::sleep(Duration::from_millis(delay))?;
                        }
                    }
                }
            }
            "dismiss_menu" => {
                if crate::windowing::gui(hwnd)["menu_mode"] != true {
                    return Err(Error::new("MENU_NOT_ACTIVE", "No hay un menú activo."));
                }
                s.send(&[key(27, 0, 0), key(27, 0, 2)], None)?;
            }
            "click" => {
                let button = p["button"].as_str().unwrap_or("left");
                let (d, u) = crate::input_compat::mouse_button_flags(button)
                    .map_err(|e| Error::new("INVALID_PARAMS", &e.to_string()))?;
                let n = crate::server::integer(p, "click_count", 1, 1, 3)?;
                crate::input_compat::validate_click(button, n as u64)
                    .map_err(|e| Error::new("INVALID_PARAMS", &e.to_string()))?;
                for i in 0..n {
                    if i > 0 {
                        crate::operation::sleep(Duration::from_millis(50))?
                    }
                    s.send(
                        &[movement(points[0])?, mouse(d, 0), mouse(u, 0)],
                        Some(points[0]),
                    )?;
                }
            }
            "scroll" => {
                let (sx, sy) = if p.get("delta").is_some() {
                    if p.get("scroll_x").is_some() || p.get("scroll_y").is_some() {
                        return Err(Error::new(
                            "INVALID_PARAMS",
                            "Usa delta o scroll_x/scroll_y.",
                        ));
                    }
                    (
                        0,
                        crate::server::integer(p, "delta", 0, -12000, 12000)? as i32,
                    )
                } else {
                    let x =
                        crate::server::integer(p, "scroll_x", 0, i32::MIN as i64, i32::MAX as i64)?
                            as i32;
                    let y =
                        crate::server::integer(p, "scroll_y", 0, i32::MIN as i64, i32::MAX as i64)?
                            as i32;
                    crate::input_compat::wheel_deltas(x, y)
                };
                if sx == 0 && sy == 0 {
                    return Err(Error::new(
                        "INVALID_PARAMS",
                        "El desplazamiento debe ser distinto de cero.",
                    ));
                }
                // One batch: somebody may be moving the pointer meanwhile.
                let mut items = vec![movement(points[0])?];
                if sy != 0 {
                    items.push(mouse(0x800, sy as u32));
                }
                if sx != 0 {
                    items.push(mouse(0x1000, sx as u32));
                }
                s.send(&items, Some(points[0]))?;
            }
            "drag" => {
                use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
                let duration = p
                    .get("duration")
                    .map_or(Some(0.5), Value::as_f64)
                    .filter(|d| d.is_finite() && (0.05..=3.0).contains(d))
                    .ok_or_else(|| {
                        Error::new(
                            "INVALID_PARAMS",
                            "duration debe estar entre 0,05 y 3 segundos.",
                        )
                    })?;
                let hold = crate::server::integer(p, "destination_hold_ms", 80, 0, 1000)? as u64;
                let (a, b) = (points[0], points[1]);
                let at_pointer = |expected: (i32, i32)| -> Result<()> {
                    let mut actual = POINT::default();
                    if unsafe { GetCursorPos(&mut actual) }.is_err()
                        || actual.x.abs_diff(expected.0) > 2
                        || actual.y.abs_diff(expected.1) > 2
                        || !crate::windowing::point_matches(
                            hwnd,
                            actual.x,
                            actual.y,
                            p["allow_owned_popups"] == true,
                        )
                    {
                        return Err(Error::new(
                            "POINTER_CHANGED",
                            "El puntero se apartó del punto verificado.",
                        ));
                    }
                    Ok(())
                };
                s.check(Some(b))?;
                s.send(&[movement(a)?], Some(a))?;
                crate::operation::sleep(Duration::from_millis(16))?;
                at_pointer(a)?;
                s.send(&[mouse(2, 0)], Some(a))?;
                let steps = (duration * 60.0).ceil() as i32;
                for i in 1..=steps {
                    crate::operation::sleep(Duration::from_secs_f64(duration / steps as f64))?;
                    let at = (
                        a.0 + ((b.0 - a.0) as f64 * i as f64 / steps as f64).round() as i32,
                        a.1 + ((b.1 - a.1) as f64 * i as f64 / steps as f64).round() as i32,
                    );
                    s.send(&[movement(at)?], Some(at))?;
                }
                let mut remaining = hold;
                while remaining > 0 {
                    let pause = remaining.min(20);
                    crate::operation::sleep(Duration::from_millis(pause))?;
                    s.check(Some(b))?;
                    remaining -= pause;
                }
                at_pointer(b)?;
                s.send(&[mouse(4, 0)], Some(b))?;
            }
            _ => {
                return Err(Error::new(
                    "METHOD_NOT_IMPLEMENTED",
                    "Método de entrada desconocido.",
                ));
            }
        }
        Ok(())
    })();
    let cleanup = s.cleanup();
    cleanup?;
    result?;
    Ok(json!({"events_sent":s.sent,"cleanup_events_sent":0}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn abi() {
        assert_eq!(size_of::<Input>(), 40)
    }
    #[test]
    fn chords() {
        assert!(chord("CTRL+A").is_ok());
        assert!(chord("Alt+F4").is_err());
        assert!(chord("Win+R").is_err());
        assert!(chord("ESC").is_err());
        assert!(chord("Ctrl+Ctrl+A").is_err());
        assert!(chord("Ctrl+A+B").is_err());
    }
    #[test]
    fn sequences_validate_all_keys_and_limits_before_input() {
        let (_, repeat, delay) =
            sequence(&json!({"keys":["ArrowUp"],"repeat":5,"delay_ms":50})).unwrap();
        assert_eq!((repeat, delay), (5, 50));
        assert!(validate_sequence(&json!({"keys":["a","Win+R"]})).is_err());
        assert!(validate_sequence(&json!({"keys":["a","b","c"],"repeat":100})).is_err());
        assert!(validate_sequence(&json!({"keys":["a"],"repeat":100,"delay_ms":1000})).is_err());
    }
}
