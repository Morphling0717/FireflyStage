pub mod gsmtc_mapper;
pub mod model;
pub mod pe;
pub mod players;
pub mod wesing_parser;
#[cfg(target_os = "windows")]
pub mod winmem;

pub use model::{
    fnv1a_64, CaptureEvent, CapturePermissionState, CapturePhase, CaptureRuntimeSettings,
    CaptureSourceKind, CaptureSourceStatus, CapturedMediaFrame,
};

use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

/// Unified controller supervising all external player collectors (`WeSing`, `GSMTC`).
pub struct CaptureManager {
    settings: Arc<RwLock<CaptureRuntimeSettings>>,
    shutdown: Arc<AtomicBool>,
    _handles: parking_lot::Mutex<Vec<std::thread::JoinHandle<()>>>,
}

impl CaptureManager {
    pub fn spawn(
        initial_settings: CaptureRuntimeSettings,
    ) -> (Self, mpsc::UnboundedReceiver<CaptureEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let settings = Arc::new(RwLock::new(initial_settings));
        let shutdown = Arc::new(AtomicBool::new(false));

        let wesing_handle = players::wesing::spawn_wesing_collector(
            tx.clone(),
            Arc::clone(&settings),
            Arc::clone(&shutdown),
        );
        let gsmtc_handle = players::gsmtc::spawn_gsmtc_collector(
            tx,
            Arc::clone(&settings),
            Arc::clone(&shutdown),
        );

        let mgr = Self {
            settings,
            shutdown,
            _handles: parking_lot::Mutex::new(vec![wesing_handle, gsmtc_handle]),
        };
        (mgr, rx)
    }

    pub fn update_settings(&self, next: CaptureRuntimeSettings) {
        *self.settings.write() = next;
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
    }
}

impl Drop for CaptureManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}
