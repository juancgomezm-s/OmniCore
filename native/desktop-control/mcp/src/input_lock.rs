//! A kernel mutex serializes complete input transactions across MCP clients.
use anyhow::Result;
use serde_json::json;
use std::sync::atomic::{AtomicU32, Ordering};
type Handle = isize;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attributes: *const u8, owner: i32, name: *const u16) -> Handle;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn ReleaseMutex(h: Handle) -> i32;
    fn CloseHandle(h: Handle) -> i32;
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
    fn CreateFileMappingW(
        file: Handle,
        attributes: *const u8,
        protect: u32,
        high: u32,
        low: u32,
        name: *const u16,
    ) -> Handle;
    fn MapViewOfFile(h: Handle, access: u32, high: u32, low: u32, size: usize) -> *mut AtomicU32;
    fn UnmapViewOfFile(ptr: *const AtomicU32) -> i32;
}
pub struct InputLock {
    mutex: Handle,
    mapping: Handle,
    owner: *mut AtomicU32,
}
impl InputLock {
    pub fn acquire() -> Result<Self> {
        unsafe {
            let mut session = 0;
            ProcessIdToSessionId(std::process::id(), &mut session);
            let desktop = crate::session::desktop_name();
            let suffix = desktop
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect::<String>();
            let name = format!("Local\\OmniDesktopControl.Input.{session}.{suffix}");
            let name16: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            let mutex = CreateMutexW(std::ptr::null(), 0, name16.as_ptr());
            if mutex == 0 {
                return Err(crate::errors::fail(
                    "INPUT_LOCK_FAILED",
                    "Cannot open the desktop input mutex.",
                    json!({}),
                ));
            }
            let mapname: Vec<u16> = format!("{name}.Owner")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mapping = CreateFileMappingW(-1, std::ptr::null(), 4, 0, 4, mapname.as_ptr());
            let owner = if mapping != 0 {
                MapViewOfFile(mapping, 6, 0, 0, 4)
            } else {
                std::ptr::null_mut()
            };
            if owner.is_null() {
                if mapping != 0 {
                    CloseHandle(mapping);
                }
                CloseHandle(mutex);
                return Err(crate::errors::fail(
                    "INPUT_LOCK_FAILED",
                    "Cannot map desktop lock ownership.",
                    json!({}),
                ));
            }
            let waited = WaitForSingleObject(mutex, 0);
            if waited != 0 && waited != 0x80 {
                let pid = (*owner).load(Ordering::Acquire);
                UnmapViewOfFile(owner);
                CloseHandle(mapping);
                CloseHandle(mutex);
                return Err(crate::errors::fail(
                    "INPUT_BUSY",
                    "Another client is controlling this desktop.",
                    json!({"owner_pid":if pid==0{None}else{Some(pid)},"session_id":session,"desktop":desktop}),
                ));
            }
            (*owner).store(std::process::id(), Ordering::Release);
            Ok(Self {
                mutex,
                mapping,
                owner,
            })
        }
    }
}
impl Drop for InputLock {
    fn drop(&mut self) {
        unsafe {
            (*self.owner).store(0, Ordering::Release);
            ReleaseMutex(self.mutex);
            UnmapViewOfFile(self.owner);
            CloseHandle(self.mapping);
            CloseHandle(self.mutex);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn other_thread_sees_owner_pid_and_lock_is_released() {
        let lock = InputLock::acquire().unwrap();
        let busy = std::thread::spawn(|| {
            InputLock::acquire()
                .map(|_| json!({"unexpected":true}))
                .unwrap_or_else(|e| crate::errors::value(&e))
        })
        .join()
        .unwrap();
        assert_eq!(busy["code"], "INPUT_BUSY");
        assert_eq!(busy["context"]["owner_pid"], std::process::id());
        drop(lock);
        assert!(InputLock::acquire().is_ok());
    }
}
