use crate::{
    native,
    server::{Error, Result, integer},
    windowing,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    UI::WindowsAndMessaging::{
        GWL_STYLE, GetWindowLongPtrW, IsZoomed, SW_MAXIMIZE, SW_RESTORE, SWP_ASYNCWINDOWPOS,
        SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindowAsync, WS_MAXIMIZEBOX, WS_THICKFRAME,
    },
};

const VERIFY: Duration = Duration::from_millis(800);

fn wait(mut matched: impl FnMut() -> Result<bool>) -> Result<bool> {
    let deadline = Instant::now() + VERIFY;
    loop {
        crate::indicator::check()?;
        if matched()? {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        crate::operation::sleep(Duration::from_millis(20))?;
    }
}

fn monitor_work_area(hwnd: HWND) -> Result<RECT> {
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        GetMonitorInfoW(
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
    };
    if !ok.as_bool()
        || monitor.rcWork.right <= monitor.rcWork.left
        || monitor.rcWork.bottom <= monitor.rcWork.top
    {
        return Err(Error::new(
            "WINDOW_LAYOUT_UNAVAILABLE",
            "No se pudo leer el área de trabajo del monitor.",
        ));
    }
    Ok(monitor.rcWork)
}

pub(crate) fn apply(
    h: native::Handle,
    target: &Value,
    fingerprint: &str,
    params: &Value,
) -> Result<Value> {
    let op = params["operation"].as_str().unwrap_or("");
    let dimensions = match op {
        "resize" => Some((
            integer(params, "width", 0, 1, 16384)? as i32,
            integer(params, "height", 0, 1, 16384)? as i32,
        )),
        "maximize" | "restore"
            if params.get("width").is_none() && params.get("height").is_none() =>
        {
            None
        }
        _ => {
            return Err(Error::new(
                "INVALID_PARAMS",
                "Usa maximize, restore o resize con width y height.",
            ));
        }
    };
    native::validate_target(h)?;
    let hwnd = HWND(h as *mut _);
    let read = || -> Result<Value> {
        let current = native::describe(h)?;
        if native::identity(&current)? != fingerprint {
            return Err(Error::new(
                "WINDOW_CHANGED",
                "Cambió la identidad de la ventana.",
            ));
        }
        Ok(current)
    };
    let before = read()?;
    if before["kind"] != "top"
        || before["visible"] != true
        || !windowing::enabled(h)
        || windowing::blocked_by(h).is_some()
    {
        return Err(Error::new(
            "WINDOW_LAYOUT_UNAVAILABLE",
            "Selecciona una ventana principal visible y sin bloqueo modal.",
        ));
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    if (op == "maximize" && style & WS_MAXIMIZEBOX.0 == 0)
        || (op == "resize" && style & WS_THICKFRAME.0 == 0)
    {
        return Err(Error::new(
            "WINDOW_LAYOUT_UNSUPPORTED",
            "La aplicación no permite ese cambio de tamaño.",
        ));
    }
    let state = || unsafe { (native::IsIconic(h) != 0, IsZoomed(hwnd).as_bool()) };
    let show = |command, want| -> Result<Value> {
        if state() == want {
            return read();
        }
        crate::indicator::check()?;
        read()?;
        let mut stable: Option<(Value, Instant)> = None;
        if !unsafe { ShowWindowAsync(hwnd, command) }.as_bool()
            || !wait(|| {
                let current = read()?;
                if state() != want
                    || current["minimized"] != want.0
                    || current["maximized"] != want.1
                {
                    stable = None;
                    return Ok(false);
                }
                // The style flags can change before the window rectangle does.
                if let Some((last, since)) = &mut stable
                    && last["bounds"] == current["bounds"]
                {
                    let ready = since.elapsed() >= Duration::from_millis(60);
                    *last = current;
                    return Ok(ready);
                }
                stable = Some((current, Instant::now()));
                Ok(false)
            })?
        {
            return Err(Error::new(
                "WINDOW_LAYOUT_NOT_CONFIRMED",
                "Windows no confirmó el estado solicitado.",
            )
            .context(json!({"window":read()?})));
        }
        Ok(stable.expect("verified window state has a sample").0)
    };
    let mut result = json!({"operation":op,"matched":true});
    let mut current = match dimensions {
        Some((width, height)) => {
            show(SW_RESTORE, (false, false))?;
            let area = monitor_work_area(hwnd)?;
            let original = native::rect(h)?;
            let width_fit = width.min(area.right - area.left);
            let height_fit = height.min(area.bottom - area.top);
            let x = original.left.clamp(area.left, area.right - width_fit);
            let y = original.top.clamp(area.top, area.bottom - height_fit);
            let planned = native::Rect {
                left: x,
                top: y,
                right: x + width_fit,
                bottom: y + height_fit,
            };
            let expected = native::bounds(planned);
            if original != planned {
                crate::indicator::check()?;
                read()?;
                unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        x,
                        y,
                        width_fit,
                        height_fit,
                        SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                }
                .map_err(|e| Error::new("WINDOW_LAYOUT_NOT_CONFIRMED", &e.to_string()))?;
            }
            let matched = wait(|| {
                let current = read()?;
                Ok(current["bounds"] == expected && state() == (false, false))
            })?;
            let current = read()?;
            if !matched
                && (current["bounds"] == native::bounds(original) || state() != (false, false))
            {
                return Err(Error::new(
                    "WINDOW_LAYOUT_NOT_CONFIRMED",
                    "La aplicación no confirmó el cambio de geometría.",
                )
                .context(json!({"window":current,"planned_bounds":expected})));
            }
            result["matched"] = json!(matched);
            result["requested_size"] = json!({"width":width,"height":height});
            result["planned_bounds"] = expected;
            result["adjusted_to_monitor"] = json!(
                width != width_fit
                    || height != height_fit
                    || x != original.left
                    || y != original.top
            );
            current
        }
        None if op == "maximize" => show(SW_MAXIMIZE, (false, true))?,
        None => show(SW_RESTORE, (false, false))?,
    };
    current["identity"] = target["identity"].clone();
    result["changed"] = json!(
        before["bounds"] != current["bounds"]
            || before["minimized"] != current["minimized"]
            || before["maximized"] != current["maximized"]
    );
    result["window"] = current;
    result["requires_fresh_observation"] = json!(true);
    Ok(result)
}
