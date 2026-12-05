use chrono::Local;
use parking_lot::Mutex;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Daily rolling file writer that tees log output to both stderr and
/// `{logs_dir}/firefly-YYYY-MM-DD.log`, automatically pruning logs older than `retain_days`.
#[derive(Clone)]
pub struct DailyLogWriter {
    inner: Arc<Mutex<DailyLogState>>,
}

struct DailyLogState {
    dir: PathBuf,
    current_date: String,
    file: Option<File>,
    retain_days: u64,
}

impl DailyLogWriter {
    pub fn new(logs_dir: impl Into<PathBuf>, retain_days: u64) -> Self {
        let dir = logs_dir.into();
        let _ = fs::create_dir_all(&dir);
        prune_old_logs(&dir, retain_days);

        let today = Local::now().format("%Y-%m-%d").to_string();
        let file = open_log_file(&dir, &today);
        Self {
            inner: Arc::new(Mutex::new(DailyLogState {
                dir,
                current_date: today,
                file,
                retain_days,
            })),
        }
    }

    pub fn write_bytes(&self, buf: &[u8]) -> io::Result<usize> {
        let _ = io::stderr().write_all(buf);
        let mut st = self.inner.lock();
        let today = Local::now().format("%Y-%m-%d").to_string();
        if st.current_date != today || st.file.is_none() {
            st.current_date = today.clone();
            st.file = open_log_file(&st.dir, &today);
            prune_old_logs(&st.dir, st.retain_days);
        }
        if let Some(f) = st.file.as_mut() {
            let _ = f.write_all(buf);
        }
        Ok(buf.len())
    }

    pub fn flush_all(&self) -> io::Result<()> {
        let _ = io::stderr().flush();
        let mut st = self.inner.lock();
        if let Some(f) = st.file.as_mut() {
            let _ = f.flush();
        }
        Ok(())
    }
}

pub struct DailyLogGuard {
    writer: DailyLogWriter,
}

impl Write for DailyLogGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.writer.write_bytes(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush_all()
    }
}

impl DailyLogWriter {
    pub fn make_guard(&self) -> DailyLogGuard {
        DailyLogGuard {
            writer: self.clone(),
        }
    }
}

fn open_log_file(dir: &Path, date_str: &str) -> Option<File> {
    let _ = fs::create_dir_all(dir);
    let path = dir.join(format!("firefly-{date_str}.log"));
    OpenOptions::new().create(true).append(true).open(path).ok()
}

pub fn prune_old_logs(dir: &Path, retain_days: u64) {
    if retain_days == 0 {
        return;
    }
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(retain_days * 86400))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if !name.starts_with("firefly-") || !name.ends_with(".log") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                if modified < cutoff {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

/// Open a local directory in the OS file manager (Explorer / Finder / xdg-open).
pub fn open_directory_in_os(dir: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer").arg(dir).spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(dir).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(dir).spawn()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn daily_log_writer_creates_and_appends_dated_log_file() {
        let dir = std::env::temp_dir().join(format!("firefly_log_test_{}", Uuid::new_v4().simple()));
        let writer = DailyLogWriter::new(&dir, 7);
        let mut guard = writer.make_guard();
        writeln!(guard, "hello firefly log").unwrap();
        guard.flush().unwrap();

        let today = Local::now().format("%Y-%m-%d").to_string();
        let log_path = dir.join(format!("firefly-{today}.log"));
        let content = fs::read_to_string(&log_path).expect("read dated log file");
        assert!(content.contains("hello firefly log"));

        let _ = fs::remove_dir_all(&dir);
    }
}
