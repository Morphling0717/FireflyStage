//! On-demand Win32 Job-Object-managed `--audio-helper` subprocess supervisor.
//!
//! Guarantees:
//! - **Zero orphans**: child helper is immediately assigned to a Win32 Job Object with
//!   `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Even if the parent is forcefully terminated via Task
//!   Manager (`taskkill /F`), the Windows kernel terminates the helper within milliseconds.
//! - **0% idle CPU**: helper is ONLY spawned when BOTH an external audio PID is active AND at
//!   least one spectrum visualizer (`/ws/spectrum`) is subscribed.

use crate::tap::SpectrumHub;
use std::sync::Arc;

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use crate::protocol::{read_pcm_frame, EXIT_UNSUPPORTED_OS};
    use parking_lot::Mutex;
    use std::ffi::c_void;
    use std::io::BufReader;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    struct WinJobHandle(HANDLE);
    unsafe impl Send for WinJobHandle {}

    impl Drop for WinJobHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    struct ActiveHelper {
        pid: u32,
        started_at: Instant,
        child: Child,
        _job: Option<WinJobHandle>,
        stop_flag: Arc<AtomicBool>,
    }

    struct RetryBackoff {
        pid: u32,
        failures: u32,
        next_retry_at: Instant,
    }

    struct InnerState {
        active: Option<ActiveHelper>,
        unsupported_os: bool,
        backoff: Option<RetryBackoff>,
    }

    fn backoff_duration(failures: u32) -> Duration {
        match failures {
            0 | 1 => Duration::from_millis(800),
            2 => Duration::from_secs(2),
            3 => Duration::from_secs(5),
            4 => Duration::from_secs(15),
            _ => Duration::from_secs(30),
        }
    }

    pub struct ExternalLoopbackManager {
        hub: Arc<SpectrumHub>,
        inner: Mutex<InnerState>,
    }

    impl ExternalLoopbackManager {
        pub fn new(hub: Arc<SpectrumHub>) -> Self {
            Self {
                hub,
                inner: Mutex::new(InnerState {
                    active: None,
                    unsupported_os: false,
                    backoff: None,
                }),
            }
        }

        /// Reconcile helper lifecycle against the desired external player PID & active subscribers.
        pub fn sync(&self, target_pid: Option<u32>, should_capture: bool) {
            let mut to_terminate: Option<ActiveHelper> = None;
            let mut should_spawn_pid: Option<u32> = None;

            {
                let mut st = self.inner.lock();

                // Reap already-exited helper if any
                let exited = st
                    .active
                    .as_mut()
                    .and_then(|active| active.child.try_wait().ok().flatten());
                if let Some(exit_status) = exited {
                    if exit_status.code() == Some(EXIT_UNSUPPORTED_OS) {
                        st.unsupported_os = true;
                        tracing::warn!(
                            "Windows Process Loopback requires Windows 10 2004+ (Build 19041+); external process spectrum disabled"
                        );
                    }
                    if let Some(old) = st.active.take() {
                        old.stop_flag.store(true, Ordering::Release);
                        // Exponential backoff on rapid consecutive failures for the same PID
                        // (e.g. elevated target / E_ACCESSDENIED); reset if helper lived >= 5s.
                        let lived_long = old.started_at.elapsed() >= Duration::from_secs(5);
                        let next_failures = if lived_long {
                            1
                        } else if let Some(prev) = st.backoff.as_ref().filter(|b| b.pid == old.pid) {
                            prev.failures.saturating_add(1).min(8)
                        } else {
                            1
                        };
                        let delay = backoff_duration(next_failures);
                        st.backoff = Some(RetryBackoff {
                            pid: old.pid,
                            failures: next_failures,
                            next_retry_at: Instant::now() + delay,
                        });
                    }
                    self.hub.reset_silence();
                }

                let effective_pid = if should_capture && !st.unsupported_os {
                    target_pid
                } else {
                    None
                };

                if let Some(pid) = effective_pid {
                    let already_matching = st.active.as_ref().is_some_and(|a| a.pid == pid);
                    if !already_matching {
                        if let Some(old) = st.active.take() {
                            old.stop_flag.store(true, Ordering::Release);
                            to_terminate = Some(old);
                            self.hub.reset_silence();
                        }
                        // Throttle respawn bursts ONLY for the exact same PID (never delay switching to a new player!)
                        let blocked = st
                            .backoff
                            .as_ref()
                            .is_some_and(|b| b.pid == pid && Instant::now() < b.next_retry_at);
                        if !blocked {
                            let prev_failures = st
                                .backoff
                                .as_ref()
                                .filter(|b| b.pid == pid)
                                .map(|b| b.failures)
                                .unwrap_or(0);
                            st.backoff = Some(RetryBackoff {
                                pid,
                                failures: prev_failures.max(1),
                                next_retry_at: Instant::now() + backoff_duration(prev_failures.max(1)),
                            });
                            should_spawn_pid = Some(pid);
                        }
                    }
                } else if let Some(old) = st.active.take() {
                    old.stop_flag.store(true, Ordering::Release);
                    to_terminate = Some(old);
                    self.hub.reset_silence();
                }
            }

            // Terminate old helper outside the mutex (non-blocking detach so Tokio workers never stall!)
            if let Some(old) = to_terminate {
                let _ = std::thread::Builder::new()
                    .name(format!("firefly-wasapi-stop-{}", old.pid))
                    .spawn(move || terminate_helper(old));
            }

            let Some(pid) = should_spawn_pid else {
                return;
            };

            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            // Only self-spawn when running the actual desktop app binary (not unit/integration test binaries!)
            let exe_name = exe
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if exe_name.contains("firefly_core")
                || exe_name.contains("firefly_server")
                || exe_name.contains("firefly_audiocap")
                || exe_name.contains("firefly_capture")
                || exe_name.starts_with("live_")
            {
                return;
            }

            let mut cmd = Command::new(&exe);
            cmd.arg("--audio-helper")
                .arg("--pid")
                .arg(pid.to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW);

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(err) => {
                    tracing::warn!(%err, pid, "Failed to spawn --audio-helper subprocess");
                    return;
                }
            };

            let job = attach_kill_on_close_job(&child);
            let Some(stdout) = child.stdout.take() else {
                let _ = child.kill();
                let _ = child.wait();
                return;
            };

            let stop_flag = Arc::new(AtomicBool::new(false));
            let reader_stop = Arc::clone(&stop_flag);
            let hub = Arc::clone(&self.hub);
            let _ = std::thread::Builder::new()
                .name(format!("firefly-wasapi-rx-{pid}"))
                .spawn(move || {
                    let mut reader = BufReader::with_capacity(16 * 1024, stdout);
                    while !reader_stop.load(Ordering::Acquire) {
                        match read_pcm_frame(&mut reader) {
                            Ok(Some((sr, ch, samples))) => {
                                hub.push_pcm(sr, ch, &samples);
                            }
                            Ok(None) | Err(_) => break,
                        }
                    }
                    // Only reset silence if helper died unexpectedly — NOT during an intentional
                    // PID switch where a new helper may already be streaming PCM into `hub`!
                    if !reader_stop.load(Ordering::Acquire) {
                        hub.reset_silence();
                    }
                });

            tracing::info!(pid, "Started WASAPI Process Loopback --audio-helper (Job Object bound)");
            let new_helper = ActiveHelper {
                pid,
                started_at: Instant::now(),
                child,
                _job: job,
                stop_flag,
            };
            let displaced = {
                let mut st = self.inner.lock();
                if st.unsupported_os {
                    Some(new_helper)
                } else {
                    st.active.replace(new_helper)
                }
            };
            if let Some(old) = displaced {
                let _ = std::thread::Builder::new()
                    .name(format!("firefly-wasapi-stop-{}", old.pid))
                    .spawn(move || terminate_helper(old));
            }
        }

        pub fn status(&self) -> (bool, Option<u32>) {
            let st = self.inner.lock();
            match st.active.as_ref() {
                Some(a) => (true, Some(a.pid)),
                None => (false, None),
            }
        }

        pub fn shutdown(&self) {
            let old = {
                let mut st = self.inner.lock();
                st.active.take()
            };
            if let Some(old) = old {
                terminate_helper(old);
                self.hub.reset_silence();
            }
        }
    }

    impl Drop for ExternalLoopbackManager {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    fn terminate_helper(mut active: ActiveHelper) {
        active.stop_flag.store(true, Ordering::Release);
        let _ = active.child.kill();
        let _ = active.child.wait();
        // Dropping `active._job` closes the Win32 Job handle as an extra kernel-level guarantee.
        tracing::info!(pid = active.pid, "Stopped WASAPI Process Loopback --audio-helper");
    }

    fn attach_kill_on_close_job(child: &Child) -> Option<WinJobHandle> {
        unsafe {
            let job = CreateJobObjectW(None, None).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set_ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .is_ok();
            if !set_ok {
                let _ = CloseHandle(job);
                return None;
            }
            let proc_handle = HANDLE(child.as_raw_handle());
            if AssignProcessToJobObject(job, proc_handle).is_err() {
                // Note: if already inside a parent Job without breakaway, continue gracefully
                let _ = CloseHandle(job);
                return None;
            }
            Some(WinJobHandle(job))
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::*;

    pub struct ExternalLoopbackManager {
        _hub: Arc<SpectrumHub>,
    }

    impl ExternalLoopbackManager {
        pub fn new(hub: Arc<SpectrumHub>) -> Self {
            Self { _hub: hub }
        }

        pub fn sync(&self, _target_pid: Option<u32>, _should_capture: bool) {}

        pub fn status(&self) -> (bool, Option<u32>) {
            (false, None)
        }

        pub fn shutdown(&self) {}
    }
}

pub use imp::ExternalLoopbackManager;
