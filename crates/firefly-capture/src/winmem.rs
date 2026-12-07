//! Strictly read-only Windows process memory, Toolhelp32 module/process enumeration, and window inspection.
//!
//! SECURITY INVARIANT:
//! - ONLY opens target processes with `PROCESS_VM_READ | PROCESS_QUERY_INFORMATION`.
//! - NEVER requests `PROCESS_VM_WRITE`, `PROCESS_VM_OPERATION`, or `PROCESS_CREATE_THREAD`.
//! - NEVER modifies target process memory or injects DLLs.

#![cfg(target_os = "windows")]

use crate::model::CapturePermissionState;
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, ERROR_ACCESS_DENIED, ERROR_BAD_LENGTH, HANDLE, HWND, LPARAM,
};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Process32FirstW, Process32NextW,
    MODULEENTRY32W, PROCESSENTRY32W, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Memory::{
    VirtualQueryEx, MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_PRIVATE, PAGE_GUARD, PAGE_NOACCESS,
    PAGE_READWRITE,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetGUIThreadInfo, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, GUITHREADINFO, GUI_INMOVESIZE,
};

#[derive(Debug, Clone)]
pub struct ProcessEntry {
    pub pid: u32,
    pub parent_pid: u32,
    pub exe_name: String,
}

#[derive(Debug, Clone)]
pub struct ModuleEntry {
    pub name: String,
    pub exe_path: String,
    pub base_addr: usize,
    pub size: usize,
}

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub tid: u32,
    pub class_name: String,
    pub title: String,
    pub visible: bool,
    pub minimized: bool,
    pub is_child: bool,
}

/// Enumerate all running Windows processes matching any executable name (case-insensitive).
pub fn find_processes_by_names(names: &[&str]) -> Vec<ProcessEntry> {
    if names.is_empty() {
        return Vec::new();
    }
    let lowered: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    let mut results = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return results;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
                let exe_lower = exe.to_ascii_lowercase();
                if lowered.iter().any(|target| target == &exe_lower) {
                    results.push(ProcessEntry {
                        pid: entry.th32ProcessID,
                        parent_pid: entry.th32ParentProcessID,
                        exe_name: exe,
                    });
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    results
}

/// Resolve the root process PID for an ordered list of candidate executable names (most specific
/// first). Crucial for multi-process apps such as Apple Music (`AMPLibraryAgent.exe` BEFORE
/// `AppleMusic.exe`) and Chromium/Spotify/Electron where `INCLUDE_TARGET_PROCESS_TREE` must target
/// the true audio-owning tree root.
pub fn find_root_pid_by_names(names: &[&str]) -> Option<u32> {
    for &name in names {
        let procs = find_processes_by_names(&[name]);
        if procs.is_empty() {
            continue;
        }
        // Prefer processes whose parent_pid is NOT in the same exe set (the tree roots!)
        let roots: Vec<&ProcessEntry> = procs
            .iter()
            .filter(|p| !procs.iter().any(|other| other.pid == p.parent_pid))
            .collect();
        if roots.len() == 1 {
            return Some(roots[0].pid);
        }
        if roots.len() > 1 {
            // Among multiple orphan/sibling roots (e.g. updater/crashpad vs main UI):
            // 1. Prefer a root owning a visible top-level window
            for r in &roots {
                if enum_windows_for_pid(r.pid)
                    .iter()
                    .any(|w| !w.is_child && w.visible)
                {
                    return Some(r.pid);
                }
            }
            // 2. When minimized to tray (no visible window), prefer a root that owns child
            //    processes in the same exe set (Chromium/Electron/CEF main browser process!)
            if let Some(parent_root) = roots
                .iter()
                .find(|r| procs.iter().any(|p| p.parent_pid == r.pid))
            {
                return Some(parent_root.pid);
            }
            // 3. Fallback: prefer a root owning a non-empty top-level window title
            for r in &roots {
                if enum_windows_for_pid(r.pid)
                    .iter()
                    .any(|w| !w.is_child && !w.title.trim().is_empty())
                {
                    return Some(r.pid);
                }
            }
            return Some(roots[0].pid);
        }
        return Some(procs[0].pid);
    }
    None
}

/// Enumerate modules of `pid` (including 32-bit WOW64 modules via `TH32CS_SNAPMODULE32`!)
/// and return the matching DLL entry (case-insensitive).
pub fn find_module(pid: u32, dll_name: &str) -> Result<Option<ModuleEntry>, CapturePermissionState> {
    let target = dll_name.to_ascii_lowercase();
    unsafe {
        // Retry on `ERROR_BAD_LENGTH` per Win32 Toolhelp32 docs (common for 32-bit WOW64 / active loader)
        let mut snap = None;
        for attempt in 0..8u8 {
            match CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) {
                Ok(h) => {
                    snap = Some(h);
                    break;
                }
                Err(_) => {
                    let err = GetLastError();
                    if err == ERROR_ACCESS_DENIED {
                        return Err(CapturePermissionState::NeedsElevation {
                            target_exe: dll_name.to_string(),
                        });
                    }
                    if err == ERROR_BAD_LENGTH && attempt < 7 {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    return Ok(None);
                }
            }
        }
        let Some(snap) = snap else {
            return Ok(None);
        };
        let mut entry = MODULEENTRY32W {
            dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Module32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szModule
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szModule.len());
                let name = String::from_utf16_lossy(&entry.szModule[..len]);
                if name.to_ascii_lowercase() == target {
                    let path_len = entry
                        .szExePath
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExePath.len());
                    let exe_path = String::from_utf16_lossy(&entry.szExePath[..path_len]);
                    found = Some(ModuleEntry {
                        name,
                        exe_path,
                        base_addr: entry.modBaseAddr as usize,
                        size: entry.modBaseSize as usize,
                    });
                    break;
                }
                if Module32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        Ok(found)
    }
}

/// Enumerate all top-level windows AND descendant child windows (`EnumChildWindows`) belonging
/// to `pid` (required for Win32 `WS_CHILD` controls such as WeSing's `CLyricRenderWnd`).
pub fn enum_windows_for_pid(pid: u32) -> Vec<WindowInfo> {
    struct Ctx {
        target_pid: u32,
        out: Vec<WindowInfo>,
    }

    unsafe fn push_window_info(hwnd: HWND, win_pid: u32, tid: u32, is_child: bool, out: &mut Vec<WindowInfo>) {
        let mut cls_buf = [0u16; 128];
        let cls_len = GetClassNameW(hwnd, &mut cls_buf).max(0) as usize;
        let class_name = String::from_utf16_lossy(&cls_buf[..cls_len.min(cls_buf.len())]);

        let mut title_buf = [0u16; 256];
        let title_len = GetWindowTextW(hwnd, &mut title_buf).max(0) as usize;
        let title = String::from_utf16_lossy(&title_buf[..title_len.min(title_buf.len())]);

        let visible = IsWindowVisible(hwnd).as_bool();
        let minimized = IsIconic(hwnd).as_bool();
        out.push(WindowInfo {
            hwnd: hwnd.0 as isize,
            pid: win_pid,
            tid,
            class_name,
            title,
            visible,
            minimized,
            is_child,
        });
    }

    unsafe extern "system" fn child_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        let mut win_pid: u32 = 0;
        let tid = GetWindowThreadProcessId(hwnd, Some(&mut win_pid));
        if win_pid == ctx.target_pid {
            push_window_info(hwnd, win_pid, tid, true, &mut ctx.out);
        }
        BOOL(1)
    }

    unsafe extern "system" fn top_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        let mut win_pid: u32 = 0;
        let tid = GetWindowThreadProcessId(hwnd, Some(&mut win_pid));
        if win_pid == ctx.target_pid {
            push_window_info(hwnd, win_pid, tid, false, &mut ctx.out);
            let _ = EnumChildWindows(hwnd, Some(child_callback), lparam);
        }
        BOOL(1)
    }

    let mut ctx = Ctx {
        target_pid: pid,
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(top_callback), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.out
}

/// Detect whether the given Win32 UI thread is actively inside a window drag/resize modal loop
/// (`GUI_INMOVESIZE`), used to suppress false pause transitions while dragging WeSing.
pub fn is_thread_in_move_size(tid: u32) -> bool {
    if tid == 0 {
        return false;
    }
    unsafe {
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(tid, &mut info).is_ok() {
            (info.flags.0 & GUI_INMOVESIZE.0) != 0
        } else {
            false
        }
    }
}

/// RAII strictly read-only handle to a Windows target process.
pub struct ProcessMemory {
    pid: u32,
    handle: HANDLE,
}

impl Drop for ProcessMemory {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

impl ProcessMemory {
    /// Open `pid` strictly with `PROCESS_VM_READ | PROCESS_QUERY_INFORMATION`.
    pub fn open_readonly(pid: u32, target_exe: &str) -> Result<Self, CapturePermissionState> {
        unsafe {
            match OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION, false, pid) {
                Ok(handle) if !handle.is_invalid() => Ok(Self { pid, handle }),
                _ => {
                    let err = GetLastError();
                    if err == ERROR_ACCESS_DENIED {
                        Err(CapturePermissionState::NeedsElevation {
                            target_exe: target_exe.to_string(),
                        })
                    } else {
                        Err(CapturePermissionState::Ok)
                    }
                }
            }
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Read exact `len` bytes starting at `addr`.
    pub fn read_bytes(&self, addr: usize, len: usize) -> Option<Vec<u8>> {
        if addr == 0 || len == 0 || len > 32 * 1024 * 1024 {
            return None;
        }
        let mut buf = vec![0u8; len];
        let mut read = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                self.handle,
                addr as *const c_void,
                buf.as_mut_ptr() as *mut c_void,
                len,
                Some(&mut read),
            )
            .is_ok()
        };
        if ok && read == len {
            Some(buf)
        } else {
            None
        }
    }

    /// Read a module image in 4 KiB page chunks so any unmapped/guard gap inside a DLL image
    /// gracefully zero-fills instead of failing the whole read.
    pub fn read_module_image(&self, base_addr: usize, size: usize) -> Option<Vec<u8>> {
        if base_addr == 0 || size == 0 || size > 32 * 1024 * 1024 {
            return None;
        }
        if let Some(full) = self.read_bytes(base_addr, size) {
            return Some(full);
        }
        let mut out = vec![0u8; size];
        let mut any_ok = false;
        let mut off = 0usize;
        while off < size {
            let chunk = (size - off).min(4096);
            let mut read = 0usize;
            let ok = unsafe {
                ReadProcessMemory(
                    self.handle,
                    (base_addr + off) as *const c_void,
                    out[off..].as_mut_ptr() as *mut c_void,
                    chunk,
                    Some(&mut read),
                )
                .is_ok()
            };
            if ok && read > 0 {
                any_ok = true;
            }
            off += chunk;
        }
        any_ok.then_some(out)
    }

    #[inline]
    pub fn read_u32(&self, addr: usize) -> Option<u32> {
        let b = self.read_bytes(addr, 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    #[inline]
    pub fn read_i32(&self, addr: usize) -> Option<i32> {
        let b = self.read_bytes(addr, 4)?;
        Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    #[inline]
    pub fn read_f32(&self, addr: usize) -> Option<f32> {
        let b = self.read_bytes(addr, 4)?;
        Some(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    #[inline]
    pub fn read_u64(&self, addr: usize) -> Option<u64> {
        let b = self.read_bytes(addr, 8)?;
        Some(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    #[inline]
    pub fn read_i64(&self, addr: usize) -> Option<i64> {
        let b = self.read_bytes(addr, 8)?;
        Some(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    #[inline]
    pub fn read_f64(&self, addr: usize) -> Option<f64> {
        let b = self.read_bytes(addr, 8)?;
        Some(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    /// Safely read a 32-bit ATL `CStringW` (whose single field at `cstring_addr` is `m_pszData: u32`,
    /// pointing to a NUL-terminated UTF-16LE buffer preceded by `CStringData { pMgr, nDataLen, nAllocLen, nRefs }`).
    pub fn read_atl_cstring_w(&self, cstring_addr: usize, max_chars: usize) -> Option<String> {
        let data_ptr = self.read_u32(cstring_addr)? as usize;
        if data_ptr < 0x10000 {
            return None;
        }
        let cap = max_chars.min(1024);

        // Fast & ultra-safe path: verify ATL `CStringData { pMgr, nDataLen, nAllocLen, nRefs }`
        if let Some(hdr) = self.read_bytes(data_ptr.saturating_sub(16), 16) {
            let n_data_len = i32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
            let n_alloc_len = i32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
            let n_refs = i32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
            if n_refs >= -1 {
                if n_data_len == 0 && (0..=65536).contains(&n_alloc_len) {
                    return Some(String::new());
                }
                if n_data_len > 0
                    && n_data_len <= cap as i32
                    && n_alloc_len >= n_data_len
                    && n_alloc_len <= 65536
                {
                    let raw = self.read_bytes(data_ptr, (n_data_len as usize) * 2)?;
                    let units: Vec<u16> = raw
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .take_while(|&u| u != 0)
                        .collect();
                    return Some(String::from_utf16_lossy(&units));
                }
            }
        }

        // Page-safe fallback: read up to page boundaries in small chunks so strings near the end
        // of a 4 KiB page followed by an unmapped/guard page never fail the entire read.
        let max_bytes = cap.min(260) * 2;
        let mut units = Vec::with_capacity(64);
        let mut cur = data_ptr;
        let mut read_total = 0usize;
        let mut any_bytes_read = false;
        while read_total < max_bytes {
            let to_page_end = 4096usize - (cur & 0xFFF);
            let chunk_len = (max_bytes - read_total).min(to_page_end).min(128) & !1usize;
            if chunk_len == 0 {
                break;
            }
            let Some(raw) = self.read_bytes(cur, chunk_len) else {
                if !any_bytes_read {
                    return None;
                }
                break;
            };
            any_bytes_read = true;
            let mut hit_nul = false;
            for c in raw.chunks_exact(2) {
                let u = u16::from_le_bytes([c[0], c[1]]);
                if u == 0 {
                    hit_nul = true;
                    break;
                }
                units.push(u);
            }
            if hit_nul {
                break;
            }
            cur = cur.saturating_add(chunk_len);
            read_total += chunk_len;
        }
        any_bytes_read.then(|| String::from_utf16_lossy(&units))
    }

    /// Scan committed private read/write 32-bit user-space heap regions (full 4 GiB WOW64
    /// `/LARGEADDRESSAWARE` address space up to `0xFFFF_0000`) for 4-byte-aligned occurrences of
    /// `vtable_va`, invoking `accept(addr)` on each candidate until it returns `Some(T)`.
    pub fn scan_private_rw_32bit_for_vtable<T, F>(
        &self,
        vtable_va: u32,
        budget: Duration,
        accept: F,
    ) -> Option<T>
    where
        F: FnMut(usize) -> Option<T>,
    {
        let mut cursor = 0x0001_0000usize;
        self.scan_private_rw_32bit_for_vtable_incremental(vtable_va, budget, &mut cursor, accept)
    }

    /// Incremental version of `scan_private_rw_32bit_for_vtable` that persists `cursor` across
    /// time-bounded ticks so high-address heap allocations are guaranteed coverage without ever
    /// spiking steady-state CPU.
    pub fn scan_private_rw_32bit_for_vtable_incremental<T, F>(
        &self,
        vtable_va: u32,
        budget: Duration,
        cursor: &mut usize,
        mut accept: F,
    ) -> Option<T>
    where
        F: FnMut(usize) -> Option<T>,
    {
        const MIN_32BIT_USER: usize = 0x0001_0000;
        const MAX_32BIT_USER: usize = 0xFFFF_0000;
        let start = Instant::now();
        let needle = vtable_va.to_le_bytes();
        let initial_cursor = if *cursor >= MIN_32BIT_USER && *cursor < MAX_32BIT_USER {
            *cursor
        } else {
            MIN_32BIT_USER
        };
        let mut addr: usize = initial_cursor;
        let mut mbi = MEMORY_BASIC_INFORMATION::default();
        let mbi_size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
        let mut chunk_buf: Vec<u8> = Vec::new();
        let mut wrapped = false;

        loop {
            if wrapped && addr >= initial_cursor {
                *cursor = MIN_32BIT_USER;
                break;
            }
            if addr >= MAX_32BIT_USER {
                if wrapped || initial_cursor <= MIN_32BIT_USER {
                    *cursor = MIN_32BIT_USER;
                    break;
                }
                wrapped = true;
                addr = MIN_32BIT_USER;
            }
            if start.elapsed() > budget {
                *cursor = addr;
                break;
            }
            let ret = unsafe {
                VirtualQueryEx(self.handle, Some(addr as *const c_void), &mut mbi, mbi_size)
            };
            if ret == 0 || mbi.RegionSize == 0 {
                *cursor = MIN_32BIT_USER;
                break;
            }
            let region_base = mbi.BaseAddress as usize;
            let region_size = mbi.RegionSize;
            let next_addr = region_base.saturating_add(region_size);
            if next_addr <= addr {
                *cursor = MIN_32BIT_USER;
                break;
            }

            let is_rw_private = mbi.State == MEM_COMMIT
                && mbi.Type == MEM_PRIVATE
                && mbi.Protect == PAGE_READWRITE
                && (mbi.Protect.0 & (PAGE_GUARD.0 | PAGE_NOACCESS.0)) == 0;

            if !is_rw_private || region_size > 32 * 1024 * 1024 {
                addr = next_addr;
                continue;
            }

            // Resume cleanly inside the region if cursor landed mid-region
            let mut off = addr.saturating_sub(region_base) & !3usize;
            while off < region_size {
                if start.elapsed() > budget {
                    *cursor = region_base.saturating_add(off);
                    return None;
                }
                let slice_len = (region_size - off).min(256 * 1024);
                chunk_buf.resize(slice_len, 0);
                let mut read = 0usize;
                let ok = unsafe {
                    ReadProcessMemory(
                        self.handle,
                        (region_base + off) as *const c_void,
                        chunk_buf.as_mut_ptr() as *mut c_void,
                        slice_len,
                        Some(&mut read),
                    )
                    .is_ok()
                };
                if ok && read >= 4 {
                    let mut i = 0usize;
                    let limit = read & !3usize;
                    while i < limit {
                        if chunk_buf[i..i + 4] == needle {
                            let candidate_addr = region_base + off + i;
                            if let Some(found) = accept(candidate_addr) {
                                *cursor = MIN_32BIT_USER;
                                return Some(found);
                            }
                        }
                        i += 4;
                    }
                }
                off += slice_len;
            }
            addr = next_addr;
        }
        None
    }
}
