//! Zero-dependency single-instance enforcement for FireflyStage Desktop.
//! Prevents launching a duplicate instance when the app is minimized to the system tray,
//! and brings the already-running window back to the foreground.

pub struct SingleInstanceGuard {
    #[cfg(target_os = "windows")]
    handle: *mut std::ffi::c_void,
}

#[cfg(target_os = "windows")]
unsafe impl Send for SingleInstanceGuard {}

/// If relaunched with `--wait-pid <OLD_PID>` (e.g. from `restart_as_admin`), wait up to 6 seconds
/// for the old process to finish shutting down and releasing its mutex & TCP port before continuing.
pub fn wait_for_parent_exit_if_requested() {
    #[cfg(target_os = "windows")]
    {
        let mut wait_pid: Option<u32> = None;
        let mut iter = std::env::args().skip(1);
        while let Some(arg) = iter.next() {
            if arg == "--wait-pid" {
                if let Some(val) = iter.next() {
                    wait_pid = val.trim().parse::<u32>().ok().filter(|&p| p > 0);
                }
            } else if let Some(rest) = arg.strip_prefix("--wait-pid=") {
                wait_pid = rest.trim().parse::<u32>().ok().filter(|&p| p > 0);
            }
        }
        if let Some(pid) = wait_pid {
            const SYNCHRONIZE: u32 = 0x0010_0000;
            unsafe {
                let h = win32::OpenProcess(SYNCHRONIZE, 0, pid);
                if !h.is_null() {
                    let _ = win32::WaitForSingleObject(h, 6000);
                    let _ = win32::CloseHandle(h);
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                win32::CloseHandle(self.handle);
            }
        }
    }
}

/// Acquire the global single-instance lock.
/// Returns `Some(guard)` if this process is the primary instance, or `None` after signaling
/// the existing instance to restore and focus its main window.
pub fn acquire_or_focus_existing() -> Option<SingleInstanceGuard> {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        let wide_name: Vec<u16> = OsStr::new("Local\\FireflyStage_SingleInstance_Mutex_v1")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        const ERROR_ACCESS_DENIED: u32 = 5;
        const ERROR_ALREADY_EXISTS: u32 = 183;

        let handle = unsafe { win32::CreateMutexW(std::ptr::null_mut(), 0, wide_name.as_ptr()) };
        if handle.is_null() {
            let err = unsafe { win32::GetLastError() };
            if err == ERROR_ACCESS_DENIED {
                // An elevated FireflyStage instance already owns the mutex -> focus it & exit!
                notify_existing_instance();
                return None;
            }
            // If mutex creation unexpectedly fails for another reason, allow launch rather than locking the user out.
            return Some(SingleInstanceGuard {
                handle: std::ptr::null_mut(),
            });
        }

        let last_err = unsafe { win32::GetLastError() };
        if last_err == ERROR_ALREADY_EXISTS {
            unsafe {
                win32::CloseHandle(handle);
            }
            notify_existing_instance();
            return None;
        }

        Some(SingleInstanceGuard { handle })
    }

    #[cfg(not(target_os = "windows"))]
    {
        Some(SingleInstanceGuard {})
    }
}

#[cfg(target_os = "windows")]
fn notify_existing_instance() {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    // 1. Primary path: ask the running FireflyStage HTTP server to restore/show its tray window.
    // Reads active port recorded at startup without touching SQLite locks, falling back to 29580.
    let port: u16 = std::fs::read_to_string(
        firefly_core::FireflyEngine::default_data_dir().join("runtime_port"),
    )
    .ok()
    .and_then(|s| s.trim().parse::<u16>().ok())
    .filter(|&p| p > 0)
    .unwrap_or(29580);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(400)) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
        let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
        let write_ok = stream
            .write_all(
                b"POST /api/system/focus_window HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .is_ok()
            && stream.flush().is_ok();
        if write_ok {
            let mut resp = [0u8; 256];
            if let Ok(n) = stream.read(&mut resp) {
                let header = std::str::from_utf8(&resp[..n]).unwrap_or("");
                if header.starts_with("HTTP/1.1 2") || header.starts_with("HTTP/1.0 2") {
                    // Existing instance already received FocusMainWindow and focused itself cleanly.
                    return;
                }
            }
        }
    }

    // 2. Direct Win32 fallback (also handles hidden tray windows if HTTP server isn't reachable).
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    let title: Vec<u16> = OsStr::new("萤幕 FireflyStage")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let hwnd = win32::FindWindowW(std::ptr::null(), title.as_ptr());
        if !hwnd.is_null() {
            const SW_SHOW: i32 = 5;
            const SW_RESTORE: i32 = 9;
            win32::ShowWindow(hwnd, SW_SHOW);
            // Only restore minimized windows — calling SW_RESTORE on a maximized window un-maximizes it!
            if win32::IsIconic(hwnd) != 0 {
                win32::ShowWindow(hwnd, SW_RESTORE);
            }
            win32::SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateMutexW(
            lp_mutex_attributes: *mut c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> *mut c_void;
        pub fn GetLastError() -> u32;
        pub fn CloseHandle(h_object: *mut c_void) -> i32;
        pub fn OpenProcess(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_process_id: u32,
        ) -> *mut c_void;
        pub fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        pub fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> *mut c_void;
        pub fn IsIconic(h_wnd: *mut c_void) -> i32;
        pub fn ShowWindow(h_wnd: *mut c_void, n_cmd_show: i32) -> i32;
        pub fn SetForegroundWindow(h_wnd: *mut c_void) -> i32;
    }
}
