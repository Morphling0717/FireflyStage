use crate::config::AppConfig;
use crate::model::{BlacklistEntry, QueueItem, SavedPlaylist};
use anyhow::Result;
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::path::Path;

pub struct Storage {
    conn: Mutex<Connection>,
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let s = Self {
            conn: Mutex::new(conn),
        };
        s.init_schema()?;
        Ok(s)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let s = Self {
            conn: Mutex::new(conn),
        };
        s.init_schema()?;
        Ok(s)
    }

    fn init_schema(&self) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA busy_timeout = 5000;
            CREATE TABLE IF NOT EXISTS kv_store (
                k TEXT PRIMARY KEY,
                v TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS queue_items (
                pos INTEGER NOT NULL,
                id TEXT PRIMARY KEY,
                payload TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS idle_items (
                pos INTEGER NOT NULL,
                id TEXT PRIMARY KEY,
                payload TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS saved_playlists (
                pos INTEGER NOT NULL,
                id TEXT PRIMARY KEY,
                payload TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS blacklist (
                id TEXT PRIMARY KEY,
                payload TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS play_history (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                id TEXT NOT NULL,
                payload TEXT NOT NULL
            );
            ",
        )?;
        Ok(())
    }

    pub fn load_config(&self) -> AppConfig {
        let mut cfg = {
            let conn = self.conn.lock();
            let res: rusqlite::Result<String> = conn.query_row(
                "SELECT v FROM kv_store WHERE k = 'app_config'",
                [],
                |row| row.get(0),
            );
            match res {
                Ok(raw) => match serde_json::from_str::<AppConfig>(&raw) {
                    Ok(parsed) => parsed,
                    Err(err) => {
                        tracing::error!(
                            %err,
                            "Failed to deserialize stored app_config; archiving raw JSON to app_config_corrupt_backup"
                        );
                        let _ = conn.execute(
                            "INSERT INTO kv_store (k, v) VALUES ('app_config_corrupt_backup', ?1)
                             ON CONFLICT(k) DO UPDATE SET v = excluded.v",
                            params![raw],
                        );
                        AppConfig::default()
                    }
                },
                Err(_) => AppConfig::default(),
            }
        };
        // Backfill any newly added providers into existing saved configs
        let defaults = AppConfig::default();
        for (k, v) in defaults.diange.sources {
            cfg.diange.sources.entry(k).or_insert(v);
        }
        let repaired = cfg.repair_mojibake();
        cfg.sanitize();
        if repaired {
            tracing::warn!(
                "Detected and automatically repaired Latin-1/UTF-8 mojibake in stored app_config"
            );
            if let Err(err) = self.save_config(&cfg) {
                tracing::error!(%err, "Failed to persist repaired app_config");
            }
        }
        cfg
    }

    pub fn save_config(&self, cfg: &AppConfig) -> Result<()> {
        let raw = serde_json::to_string(cfg)?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO kv_store (k, v) VALUES ('app_config', ?1)
             ON CONFLICT(k) DO UPDATE SET v = excluded.v",
            params![raw],
        )?;
        Ok(())
    }

    pub fn load_sessions(&self) -> HashMap<String, String> {
        let conn = self.conn.lock();
        let res: rusqlite::Result<String> = conn.query_row(
            "SELECT v FROM kv_store WHERE k = 'provider_sessions'",
            [],
            |row| row.get(0),
        );
        res.ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save_sessions(&self, sessions: &HashMap<String, String>) -> Result<()> {
        let raw = serde_json::to_string(sessions)?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO kv_store (k, v) VALUES ('provider_sessions', ?1)
             ON CONFLICT(k) DO UPDATE SET v = excluded.v",
            params![raw],
        )?;
        Ok(())
    }

    pub fn load_queue(&self) -> Vec<QueueItem> {
        self.load_items_table("queue_items")
    }

    pub fn save_queue(&self, items: &[QueueItem]) -> Result<()> {
        self.save_items_table("queue_items", items)
    }

    /// Persist the currently playing viewer/host item so unfinished playback isn't lost on app restart.
    pub fn save_last_now_playing(&self, item: Option<&QueueItem>) -> Result<()> {
        let conn = self.conn.lock();
        match item {
            Some(it) => {
                let raw = serde_json::to_string(it)?;
                conn.execute(
                    "INSERT INTO kv_store (k, v) VALUES ('last_now_playing', ?1)
                     ON CONFLICT(k) DO UPDATE SET v = excluded.v",
                    params![raw],
                )?;
            }
            None => {
                conn.execute("DELETE FROM kv_store WHERE k = 'last_now_playing'", [])?;
            }
        }
        Ok(())
    }

    pub fn load_last_now_playing(&self) -> Option<QueueItem> {
        let conn = self.conn.lock();
        let res: rusqlite::Result<String> = conn.query_row(
            "SELECT v FROM kv_store WHERE k = 'last_now_playing'",
            [],
            |row| row.get(0),
        );
        res.ok()
            .and_then(|raw| serde_json::from_str::<QueueItem>(&raw).ok())
    }

    pub fn load_idle_playlist(&self) -> Vec<QueueItem> {
        self.load_items_table("idle_items")
    }

    pub fn save_idle_playlist(&self, items: &[QueueItem]) -> Result<()> {
        self.save_items_table("idle_items", items)
    }

    pub fn load_saved_playlists(&self) -> Vec<SavedPlaylist> {
        let conn = self.conn.lock();
        let mut playlists: Vec<SavedPlaylist> = conn
            .prepare("SELECT payload FROM saved_playlists ORDER BY pos ASC")
            .and_then(|mut stmt| {
                let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
                Ok(rows
                    .flatten()
                    .filter_map(|raw| serde_json::from_str::<SavedPlaylist>(&raw).ok())
                    .collect())
            })
            .unwrap_or_default();
        drop(conn);

        if playlists.is_empty() {
            let legacy_idle = self.load_idle_playlist();
            playlists.push(SavedPlaylist::new("default", "默认空闲歌单", legacy_idle));
        }
        playlists
    }

    pub fn save_saved_playlists(&self, playlists: &[SavedPlaylist]) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM saved_playlists", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO saved_playlists (pos, id, payload) VALUES (?1, ?2, ?3)",
            )?;
            for (idx, pl) in playlists.iter().enumerate() {
                let raw = serde_json::to_string(pl)?;
                stmt.execute(params![idx as i64, pl.id, raw])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn load_items_table(&self, table: &str) -> Vec<QueueItem> {
        let conn = self.conn.lock();
        let sql = format!("SELECT payload FROM {table} ORDER BY pos ASC");
        let mut stmt = match conn.prepare(&sql) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = match stmt.query_map([], |row| row.get::<_, String>(0)) {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };
        rows.flatten()
            .filter_map(|raw| serde_json::from_str(&raw).ok())
            .collect()
    }

    fn save_items_table(&self, table: &str, items: &[QueueItem]) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute(&format!("DELETE FROM {table}"), [])?;
        {
            let sql = format!("INSERT OR REPLACE INTO {table} (pos, id, payload) VALUES (?1, ?2, ?3)");
            let mut stmt = tx.prepare(&sql)?;
            for (idx, item) in items.iter().enumerate() {
                let raw = serde_json::to_string(item)?;
                stmt.execute(params![idx as i64, item.id, raw])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_blacklist(&self) -> Vec<BlacklistEntry> {
        let conn = self.conn.lock();
        let mut stmt = match conn.prepare("SELECT payload FROM blacklist") {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = match stmt.query_map([], |row| row.get::<_, String>(0)) {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };
        rows.flatten()
            .filter_map(|raw| serde_json::from_str(&raw).ok())
            .collect()
    }

    pub fn save_blacklist(&self, entries: &[BlacklistEntry]) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM blacklist", [])?;
        {
            let mut stmt =
                tx.prepare("INSERT OR REPLACE INTO blacklist (id, payload) VALUES (?1, ?2)")?;
            for entry in entries {
                let raw = serde_json::to_string(entry)?;
                stmt.execute(params![entry.id, raw])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn append_history(&self, item: &QueueItem) -> Result<()> {
        let raw = serde_json::to_string(item)?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO play_history (id, payload) VALUES (?1, ?2)",
            params![item.id, raw],
        )?;
        // Keep latest 200 history rows
        conn.execute(
            "DELETE FROM play_history WHERE seq NOT IN (
                SELECT seq FROM play_history ORDER BY seq DESC LIMIT 200
            )",
            [],
        )?;
        Ok(())
    }

    pub fn load_history(&self, limit: usize) -> Vec<QueueItem> {
        let conn = self.conn.lock();
        let mut stmt = match conn
            .prepare("SELECT payload FROM play_history ORDER BY seq DESC LIMIT ?1")
        {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = match stmt.query_map(params![limit as i64], |row| row.get::<_, String>(0)) {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };
        rows.flatten()
            .filter_map(|raw| serde_json::from_str(&raw).ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BlacklistKind, PlaybackMode, RequestPriority};
    use firefly_liveroom::LiveUser;
    use firefly_miaosic::{MediaInfo, MediaKind, MediaMeta, Picture};

    #[test]
    fn sqlite_roundtrip_persists_config_queue_and_blacklist() {
        let db = Storage::open_in_memory().unwrap();
        let mut cfg = AppConfig::default();
        cfg.server_port = 30123;
        cfg.overlay.theme = "vinyl".into();
        db.save_config(&cfg).unwrap();
        let loaded_cfg = db.load_config();
        assert_eq!(loaded_cfg.server_port, 30123);
        assert_eq!(loaded_cfg.overlay.theme, "vinyl");

        let item = QueueItem::new(
            MediaInfo {
                title: "夜曲".into(),
                artist: "周杰伦".into(),
                artists: vec!["周杰伦".into()],
                album: "十一月的萧邦".into(),
                cover: Picture::default(),
                duration_secs: Some(226),
                media_kind: MediaKind::Audio,
                meta: MediaMeta::new("netease", "186016"),
            },
            LiveUser::host(),
            PlaybackMode::AudioOnly,
            RequestPriority::Host,
            false,
        );
        db.save_queue(&[item.clone()]).unwrap();
        assert_eq!(db.load_queue().len(), 1);
        assert_eq!(db.load_queue()[0].media.title, "夜曲");

        let bl = BlacklistEntry::new(BlacklistKind::Keyword, "禁忌词", false, "测试");
        db.save_blacklist(&[bl]).unwrap();
        assert_eq!(db.load_blacklist().len(), 1);
    }
}
