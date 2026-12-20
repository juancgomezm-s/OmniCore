//! Read-only session diagnostics. RDP client minimization is not server-observable.
use serde_json::{Value, json};
use windows::Win32::{
    Foundation::HANDLE,
    System::{RemoteDesktop::*, StationsAndDesktops::*},
};
pub fn desktop_name() -> String {
    unsafe {
        let desktop = GetThreadDesktop(windows::Win32::System::Threading::GetCurrentThreadId());
        let Ok(desktop) = desktop else {
            return "unknown".into();
        };
        let mut name = [0u16; 256];
        let mut needed = 0;
        if GetUserObjectInformationW(
            HANDLE(desktop.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            512,
            Some(&mut needed),
        )
        .is_ok()
        {
            String::from_utf16_lossy(&name[..name.iter().position(|v| *v == 0).unwrap_or(256)])
        } else {
            "unknown".into()
        }
    }
}
pub fn inspect() -> Value {
    unsafe {
        let mut id = 0;
        let _ = ProcessIdToSessionId(std::process::id(), &mut id);
        let mut ptr = windows::core::PWSTR::null();
        let mut bytes = 0;
        let mut connected = None;
        let mut locked = None;
        let mut query_error = None;
        let mut query_bytes = 0;
        if WTSQuerySessionInformationW(None, id, WTSSessionInfoEx, &mut ptr, &mut bytes).is_ok() {
            query_bytes = bytes;
            if bytes as usize >= std::mem::size_of::<WTSINFOEXW>() {
                let info = &*(ptr.0 as *const WTSINFOEXW);
                if info.Level == 1 {
                    let data = info.Data.WTSInfoExLevel1;
                    connected = Some(data.SessionState == WTSActive);
                    locked = match data.SessionFlags {
                        0 => Some(true),
                        1 => Some(false),
                        _ => None,
                    };
                }
            }
            WTSFreeMemory(ptr.0.cast());
        } else {
            query_error = Some(windows::core::Error::from_win32().code().0);
        }
        let remote = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_REMOTESESSION,
        ) != 0;
        let input = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS);
        let input_available = input.is_ok();
        let mut input_name = None;
        if let Ok(d) = input {
            let mut name = [0u16; 256];
            let mut needed = 0;
            if GetUserObjectInformationW(
                HANDLE(d.0),
                UOI_NAME,
                Some(name.as_mut_ptr().cast()),
                512,
                Some(&mut needed),
            )
            .is_ok()
            {
                input_name = Some(String::from_utf16_lossy(
                    &name[..name.iter().position(|v| *v == 0).unwrap_or(256)],
                ));
            }
            let _ = CloseDesktop(d);
        }
        if input_name
            .as_deref()
            .is_some_and(|s| !s.eq_ignore_ascii_case("Default"))
        {
            locked = Some(true);
        }
        let mut station_name = String::new();
        let mut station_visible = None;
        if let Ok(station) = GetProcessWindowStation() {
            let mut name = [0u16; 256];
            let mut needed = 0;
            if GetUserObjectInformationW(
                HANDLE(station.0),
                UOI_NAME,
                Some(name.as_mut_ptr().cast()),
                512,
                Some(&mut needed),
            )
            .is_ok()
            {
                station_name = String::from_utf16_lossy(
                    &name[..name.iter().position(|v| *v == 0).unwrap_or(256)],
                );
            }
            let mut flags = USEROBJECTFLAGS::default();
            if GetUserObjectInformationW(
                HANDLE(station.0),
                UOI_FLAGS,
                Some((&mut flags as *mut USEROBJECTFLAGS).cast()),
                std::mem::size_of::<USEROBJECTFLAGS>() as u32,
                Some(&mut needed),
            )
            .is_ok()
            {
                station_visible = Some(flags.dwFlags & 1 != 0);
            }
        }
        let interactive = id != 0
            && desktop_name().eq_ignore_ascii_case("Default")
            && station_visible != Some(false);
        let foreground = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as usize;
        let layout_ready =
            interactive && locked != Some(true) && connected != Some(false) && input_available;
        json!({"id":id,"window_station":station_name,"window_station_visible":station_visible,"desktop":desktop_name(),"input_desktop":input_name,"interactive":interactive,"locked":locked,"input_desktop_available":input_available,"foreground_hwnd":foreground,"connected":connected,"session_query_error":query_error,"session_query_bytes":query_bytes,"rdp":{"is_remote":remote,"client_minimized":Value::Null,"minimized_detection":"Not observable from a server-side process; verify the RDP client remains visible."},"window_layout_ready":layout_ready,"ready":layout_ready && foreground!=0})
    }
}
