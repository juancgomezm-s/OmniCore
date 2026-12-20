//! Select a capture API before starting the isolated engine worker.
//! Server 2019 (17763) lacks WGC's HWND interop, but supports PrintWindow.
use anyhow::{Result, bail};
use serde::Serialize;

pub const MINIMUM_BUILD: u32 = 17763;
pub const WGC_MINIMUM_BUILD: u32 = 18362;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct WindowsVersion {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
}
impl WindowsVersion {
    pub fn current() -> Result<Self> {
        #[repr(C)]
        struct VersionInfo {
            size: u32,
            major: u32,
            minor: u32,
            build: u32,
            platform: u32,
            service_pack: [u16; 128],
        }
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn RtlGetVersion(info: *mut VersionInfo) -> i32;
        }
        let mut info = VersionInfo {
            size: std::mem::size_of::<VersionInfo>() as u32,
            major: 0,
            minor: 0,
            build: 0,
            platform: 0,
            service_pack: [0; 128],
        };
        if unsafe { RtlGetVersion(&mut info) } < 0 {
            bail!("No se pudo detectar la versión real de Windows");
        }
        let version = Self {
            major: info.major,
            minor: info.minor,
            build: info.build,
        };
        if !version.supported() {
            bail!(
                "Se requiere Windows 10 1809 / Server 2019 (17763) o posterior; detectado {}.{}.{}",
                version.major,
                version.minor,
                version.build
            );
        }
        Ok(version)
    }
    pub fn supported(self) -> bool {
        self.major > 10 || (self.major == 10 && self.build >= MINIMUM_BUILD)
    }
    pub fn wgc_available(self) -> bool {
        self.major > 10 || (self.major == 10 && self.build >= WGC_MINIMUM_BUILD)
    }
    pub fn capture_backend(self, requested: Option<&str>) -> Result<&'static str> {
        match requested.unwrap_or("auto") {
            "auto" => Ok(if self.wgc_available() {
                "wgc"
            } else {
                "printwindow"
            }),
            "wgc" if !self.wgc_available() => bail!(
                "WGC_UNSUPPORTED: la captura WGC por HWND requiere Windows 10 1903 (18362). Usa auto o printwindow en Windows Server 2019."
            ),
            "wgc" => Ok("wgc"),
            "printwindow" => Ok("printwindow"),
            "screen_gdi" => Ok("screen_gdi"),
            _ => bail!("capture_backend must be auto, wgc, printwindow or screen_gdi"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn windows(build: u32) -> WindowsVersion {
        WindowsVersion {
            major: 10,
            minor: 0,
            build,
        }
    }
    #[test]
    fn server_2019_uses_printwindow_without_wgc() {
        let server = windows(17763);
        assert!(server.supported());
        assert_eq!(server.capture_backend(None).unwrap(), "printwindow");
        assert_eq!(server.capture_backend(Some("auto")).unwrap(), "printwindow");
        assert!(server.capture_backend(Some("wgc")).is_err());
    }
    #[test]
    fn wgc_boundary_and_explicit_backends_are_preserved() {
        assert_eq!(windows(18361).capture_backend(None).unwrap(), "printwindow");
        assert_eq!(windows(18362).capture_backend(None).unwrap(), "wgc");
        assert_eq!(
            windows(26100).capture_backend(Some("printwindow")).unwrap(),
            "printwindow"
        );
        assert_eq!(
            windows(17763).capture_backend(Some("screen_gdi")).unwrap(),
            "screen_gdi"
        );
        assert!(windows(17763).capture_backend(Some("unknown")).is_err());
        assert!(!windows(17762).supported());
    }
    #[test]
    fn actual_windows_version_is_detected_without_manifest_emulation() {
        let version = WindowsVersion::current().unwrap();
        assert!(version.supported());
        assert!(version.build > 0);
    }
}
