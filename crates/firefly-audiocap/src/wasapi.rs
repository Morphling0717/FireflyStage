//! Windows 10 2004+ WASAPI Process Loopback (`VAD\Process_Loopback`) helper entry point.
//!
//! Exclusively captures audio emitted by `target_pid` and its child process tree
//! (`PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE`), completely isolating the streamer's
//! microphone, game audio, and voice chat from the OBS audio spectrum!

#![cfg(target_os = "windows")]

use crate::protocol::{write_pcm_frame, EXIT_UNSUPPORTED_OS};
use std::io::BufWriter;
use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, E_NOTIMPL, HANDLE, STILL_ACTIVE,
    WAIT_OBJECT_0,
};
use windows::Win32::Media::Audio::{
    ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDCLNT_S_BUFFER_EMPTY, AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, IAgileObject, IAgileObject_Impl, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetExitCodeProcess, OpenProcess, SetEvent, WaitForSingleObject,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Variant::VT_BLOB;
use windows_core::{implement, Interface, Result as WinResult, HRESULT, PROPVARIANT};

const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 3;
const CAPTURE_SAMPLE_RATE: u32 = 48_000;
const CAPTURE_CHANNELS: u16 = 2;

/// RAII wrapper around a Win32 event handle shared via `Arc` between `run_capture_inner` and
/// the COM `ActivationHandler`, guaranteeing `CloseHandle` runs ONLY after both sides drop
/// (preventing use-after-close on activation timeout).
struct OwnedEventHandle(HANDLE);
unsafe impl Send for OwnedEventHandle {}
unsafe impl Sync for OwnedEventHandle {}

impl Drop for OwnedEventHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct ActivationHandler {
    event: Arc<OwnedEventHandle>,
}

impl IAgileObject_Impl for ActivationHandler_Impl {}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
    fn ActivateCompleted(
        &self,
        _activateoperation: Option<&IActivateAudioInterfaceAsyncOperation>,
    ) -> WinResult<()> {
        unsafe {
            let _ = SetEvent(self.event.0);
        }
        Ok(())
    }
}

/// Run the headless WASAPI Process Loopback capture loop, writing framed `FFPC` stereo 48kHz f32
/// PCM chunks to `stdout` until the parent closes the pipe or `target_pid` exits.
pub fn run_audio_helper_stdio(target_pid: u32) -> i32 {
    if target_pid == 0 {
        return 1;
    }
    let com_inited = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let code = run_capture_inner(target_pid);
    if com_inited {
        unsafe {
            CoUninitialize();
        }
    }
    code
}

fn is_process_alive(pid: u32) -> bool {
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let mut exit_code: u32 = 0;
                let ok = GetExitCodeProcess(h, &mut exit_code).is_ok();
                let _ = CloseHandle(h);
                ok && exit_code == STILL_ACTIVE.0 as u32
            }
            Err(_) => {
                // Restricted/PPL/higher-privilege process still exists -> treat ACCESS_DENIED as alive
                // so the helper never enters a 600ms exit/respawn loop!
                GetLastError() == ERROR_ACCESS_DENIED
            }
        }
    }
}

#[repr(C)]
struct RtlOsVersionInfoW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(info: *mut RtlOsVersionInfoW) -> i32;
}

/// True on Windows 10 2004+ (Build 19041+) / Windows 11, where `VAD\Process_Loopback` exists.
fn is_process_loopback_os_supported() -> bool {
    let mut info = RtlOsVersionInfoW {
        dw_os_version_info_size: std::mem::size_of::<RtlOsVersionInfoW>() as u32,
        dw_major_version: 0,
        dw_minor_version: 0,
        dw_build_number: 0,
        dw_platform_id: 0,
        sz_csd_version: [0; 128],
    };
    let status = unsafe { RtlGetVersion(&mut info) };
    if status != 0 {
        return true; // Fail open and let WASAPI decide
    }
    info.dw_major_version > 10 || (info.dw_major_version == 10 && info.dw_build_number >= 19041)
}

fn run_capture_inner(target_pid: u32) -> i32 {
    if !is_process_loopback_os_supported() {
        return EXIT_UNSUPPORTED_OS;
    }
    // Dead/restarted PIDs cause WASAPI to return `E_INVALIDARG`; exit cleanly with code 1
    // (transient) rather than misclassifying the OS as unsupported!
    if !is_process_alive(target_pid) {
        return 1;
    }

    let activate_event = match unsafe { CreateEventW(None, false, false, None) } {
        Ok(h) => Arc::new(OwnedEventHandle(h)),
        Err(_) => return 1,
    };

    let handler: IActivateAudioInterfaceCompletionHandler = ActivationHandler {
        event: Arc::clone(&activate_event),
    }
    .into();

    // Stack-allocated activation params; wrap PROPVARIANT in ManuallyDrop so PropVariantClear
    // NEVER attempts CoTaskMemFree on stack memory!
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: target_pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };

    let raw_prop = windows_core::imp::PROPVARIANT {
        Anonymous: windows_core::imp::PROPVARIANT_0 {
            Anonymous: windows_core::imp::PROPVARIANT_0_0 {
                vt: VT_BLOB.0,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: windows_core::imp::PROPVARIANT_0_0_0 {
                    blob: windows_core::imp::BLOB {
                        cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: (&mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS).cast::<u8>(),
                    },
                },
            },
        },
    };
    let prop: ManuallyDrop<PROPVARIANT> =
        ManuallyDrop::new(unsafe { std::mem::transmute::<windows_core::imp::PROPVARIANT, PROPVARIANT>(raw_prop) });

    let op = match unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*prop),
            &handler,
        )
    } {
        Ok(o) => o,
        Err(err) => {
            if err.code() == E_NOTIMPL {
                return EXIT_UNSUPPORTED_OS;
            }
            return 1;
        }
    };

    let wait_res = unsafe { WaitForSingleObject(activate_event.0, 4000) };
    if wait_res != WAIT_OBJECT_0 {
        return 1;
    }

    let mut activate_hr = HRESULT(0);
    let mut activated_unknown = None;
    if unsafe { op.GetActivateResult(&mut activate_hr, &mut activated_unknown) }.is_err() {
        return 1;
    }
    if activate_hr.is_err() {
        if activate_hr == E_NOTIMPL {
            return EXIT_UNSUPPORTED_OS;
        }
        return 1;
    }

    let Some(unknown) = activated_unknown else {
        return 1;
    };
    let Ok(audio_client) = unknown.cast::<IAudioClient>() else {
        return 1;
    };

    let fmt = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT_TAG,
        nChannels: CAPTURE_CHANNELS,
        nSamplesPerSec: CAPTURE_SAMPLE_RATE,
        nAvgBytesPerSec: CAPTURE_SAMPLE_RATE * (CAPTURE_CHANNELS as u32) * 4,
        nBlockAlign: CAPTURE_CHANNELS * 4,
        wBitsPerSample: 32,
        cbSize: 0,
    };

    let stream_flags = AUDCLNT_STREAMFLAGS_LOOPBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK;

    let init_ok = unsafe {
        audio_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            stream_flags,
            200_000, // 20 ms buffer
            0,
            &fmt,
            None,
        )
    }
    .is_ok();
    if !init_ok {
        let fallback_flags = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        if unsafe {
            audio_client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                fallback_flags,
                200_000,
                0,
                &fmt,
                None,
            )
        }
        .is_err()
        {
            return 1;
        }
    }

    let sample_event = match unsafe { CreateEventW(None, false, false, None) } {
        Ok(h) => h,
        Err(_) => return 1,
    };
    if unsafe { audio_client.SetEventHandle(sample_event) }.is_err() {
        unsafe {
            let _ = CloseHandle(sample_event);
        }
        return 1;
    }

    let Ok(capture_client) = (unsafe { audio_client.GetService::<IAudioCaptureClient>() }) else {
        unsafe {
            let _ = CloseHandle(sample_event);
        }
        return 1;
    };

    if unsafe { audio_client.Start() }.is_err() {
        unsafe {
            let _ = CloseHandle(sample_event);
        }
        return 1;
    }

    let stdout = std::io::stdout();
    let mut writer = BufWriter::with_capacity(16 * 1024, stdout.lock());
    let mut scratch: Vec<f32> = Vec::with_capacity(4096);
    let mut last_alive_check = Instant::now();
    let mut silent_streak: u32 = 0;

    loop {
        unsafe {
            let _ = WaitForSingleObject(sample_event, 35);
        }

        if last_alive_check.elapsed() >= Duration::from_millis(600) {
            last_alive_check = Instant::now();
            if !is_process_alive(target_pid) {
                break;
            }
        }

        loop {
            let packet_frames = match unsafe { capture_client.GetNextPacketSize() } {
                Ok(n) => n,
                Err(_) => {
                    unsafe {
                        let _ = audio_client.Stop();
                        let _ = CloseHandle(sample_event);
                    }
                    return 0;
                }
            };
            if packet_frames == 0 {
                break;
            }

            let mut data_ptr = std::ptr::null_mut::<u8>();
            let mut frames_avail: u32 = 0;
            let mut flags: u32 = 0;
            if let Err(err) = unsafe {
                capture_client.GetBuffer(
                    &mut data_ptr,
                    &mut frames_avail,
                    &mut flags,
                    None,
                    None,
                )
            } {
                if err.code() == AUDCLNT_S_BUFFER_EMPTY {
                    break;
                }
                // Endpoint invalidated (e.g. headphones/Bluetooth switched) or stream broken:
                // exit cleanly so the supervisor respawns on the new default endpoint!
                unsafe {
                    let _ = audio_client.Stop();
                    let _ = CloseHandle(sample_event);
                }
                return 1;
            }

            scratch.clear();
            let sample_count = (frames_avail as usize) * (CAPTURE_CHANNELS as usize);
            let is_silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null();
            if sample_count > 0 {
                if is_silent {
                    silent_streak = silent_streak.saturating_add(1);
                    if silent_streak <= 12 {
                        scratch.resize(sample_count, 0.0f32);
                    }
                } else {
                    silent_streak = 0;
                    // Alignment-safe byte decoding (avoids UB if WASAPI returns non-4-byte-aligned buffer)
                    let raw_bytes =
                        unsafe { std::slice::from_raw_parts(data_ptr, sample_count * 4) };
                    scratch.extend(
                        raw_bytes
                            .chunks_exact(4)
                            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])),
                    );
                }
            }

            let _ = unsafe { capture_client.ReleaseBuffer(frames_avail) };

            if !scratch.is_empty()
                && write_pcm_frame(&mut writer, CAPTURE_SAMPLE_RATE, CAPTURE_CHANNELS, &scratch)
                    .is_err()
            {
                // Parent closed stdout pipe -> clean shutdown!
                unsafe {
                    let _ = audio_client.Stop();
                    let _ = CloseHandle(sample_event);
                }
                return 0;
            }
        }
    }

    unsafe {
        let _ = audio_client.Stop();
        let _ = CloseHandle(sample_event);
    }
    0
}

#[cfg(test)]
mod live_tests {
    use super::*;

    #[test]
    #[ignore = "Live Windows 10/11 WASAPI Process Loopback activation & capture probe"]
    fn live_probe_wasapi_process_loopback_activation() {
        let target_pid: u32 = std::env::var("FF_TEST_PID")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(std::process::id);
        println!("[WASAPI LIVE] Probing Process Loopback on PID={target_pid}");
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };

        let activate_event = Arc::new(OwnedEventHandle(
            unsafe { CreateEventW(None, false, false, None) }.expect("CreateEventW"),
        ));
        let handler: IActivateAudioInterfaceCompletionHandler = ActivationHandler {
            event: Arc::clone(&activate_event),
        }
        .into();

        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: target_pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        let raw_prop = windows_core::imp::PROPVARIANT {
            Anonymous: windows_core::imp::PROPVARIANT_0 {
                Anonymous: windows_core::imp::PROPVARIANT_0_0 {
                    vt: VT_BLOB.0,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: windows_core::imp::PROPVARIANT_0_0_0 {
                        blob: windows_core::imp::BLOB {
                            cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                            pBlobData: (&mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS).cast::<u8>(),
                        },
                    },
                },
            },
        };
        let prop: ManuallyDrop<PROPVARIANT> = ManuallyDrop::new(unsafe {
            std::mem::transmute::<windows_core::imp::PROPVARIANT, PROPVARIANT>(raw_prop)
        });

        let op = unsafe {
            ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&*prop),
                &handler,
            )
        }
        .expect("ActivateAudioInterfaceAsync");
        let wait = unsafe { WaitForSingleObject(activate_event.0, 4000) };
        println!("[WASAPI LIVE] WaitForSingleObject={:?}", wait);
        assert_eq!(wait, WAIT_OBJECT_0);

        let mut activate_hr = HRESULT(0);
        let mut activated_unknown = None;
        let get_res = unsafe { op.GetActivateResult(&mut activate_hr, &mut activated_unknown) };
        println!("[WASAPI LIVE] 2nd GetActivateResult={:?} activate_hr=0x{:08X} has_unk={}", get_res, activate_hr.0, activated_unknown.is_some());
        get_res.expect("GetActivateResult");
        assert!(activate_hr.is_ok(), "activate_hr failed: 0x{:08X}", activate_hr.0);

        let audio_client = activated_unknown.expect("activated_unknown").cast::<IAudioClient>().expect("cast IAudioClient");
        let fmt = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT_TAG,
            nChannels: CAPTURE_CHANNELS,
            nSamplesPerSec: CAPTURE_SAMPLE_RATE,
            nAvgBytesPerSec: CAPTURE_SAMPLE_RATE * (CAPTURE_CHANNELS as u32) * 4,
            nBlockAlign: CAPTURE_CHANNELS * 4,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let stream_flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
            | AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        let init_res = unsafe {
            audio_client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                stream_flags,
                200_000,
                0,
                &fmt,
                None,
            )
        };
        println!("[WASAPI LIVE] Initialize(AUTOCONVERTPCM|SRC_DEFAULT_QUALITY|EVENTCALLBACK) = {:?}", init_res);
        if init_res.is_err() {
            let fallback_flags = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
            let init2 = unsafe {
                audio_client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    fallback_flags,
                    200_000,
                    0,
                    &fmt,
                    None,
                )
            };
            println!("[WASAPI LIVE] Fallback Initialize(LOOPBACK|EVENTCALLBACK) = {:?}", init2);
            init2.expect("fallback Initialize");
        }

        let sample_event = unsafe { CreateEventW(None, false, false, None) }.expect("sample_event");
        unsafe { audio_client.SetEventHandle(sample_event) }.expect("SetEventHandle");
        let capture_client = unsafe { audio_client.GetService::<IAudioCaptureClient>() }.expect("GetService");
        unsafe { audio_client.Start() }.expect("Start");

        let mut packets = 0usize;
        let mut total_frames = 0u64;
        let mut non_silent_frames = 0u64;
        let deadline = Instant::now() + Duration::from_millis(600);
        while Instant::now() < deadline {
            unsafe { let _ = WaitForSingleObject(sample_event, 35); }
            while let Ok(pf) = unsafe { capture_client.GetNextPacketSize() } {
                if pf == 0 { break; }
                let mut ptr = std::ptr::null_mut::<u8>();
                let mut frames = 0u32;
                let mut flags = 0u32;
                if unsafe { capture_client.GetBuffer(&mut ptr, &mut frames, &mut flags, None, None) }.is_ok() {
                    packets += 1;
                    total_frames += frames as u64;
                    if (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) == 0 && !ptr.is_null() {
                        non_silent_frames += frames as u64;
                    }
                    let _ = unsafe { capture_client.ReleaseBuffer(frames) };
                } else {
                    break;
                }
            }
        }
        unsafe {
            let _ = audio_client.Stop();
            let _ = CloseHandle(sample_event);
            if com { CoUninitialize(); }
        }
        println!("[WASAPI LIVE] SUCCESS! packets={packets} total_frames={total_frames} non_silent_frames={non_silent_frames}");
        assert!(packets > 0, "expected at least one WASAPI Process Loopback packet within 600ms");
    }
}
