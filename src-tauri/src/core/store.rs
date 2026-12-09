use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::core::error::{AppError, AppResult};
use crate::core::types::{
    AppSettings, AuditEntry, DbStats, RiskLevel, SceneProfile, SnapshotRecord,
};

const SETTINGS_KEY: &str = "app_settings";
const SANDBOX_NOTE_KEY: &str = "sandbox_note";

pub struct Store {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> AppResult<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| AppError::Storage(format!("无法创建数据目录: {e}")))?;
        }
        let conn = Connection::open(&path)?;
        let store = Self {
            conn: Mutex::new(conn),
            path,
        };
        store.init_schema()?;
        Ok(store)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> AppResult<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self {
            conn: Mutex::new(conn),
            path: PathBuf::from(":memory:"),
        };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> AppResult<()> {
        let conn = self.conn.lock();
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA cache_size = -512;
            PRAGMA temp_store = MEMORY;
            PRAGMA mmap_size = 0;

            CREATE TABLE IF NOT EXISTS schema_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS kv_store (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS snapshots (
                id TEXT PRIMARY KEY,
                created_at TEXT NOT NULL,
                module TEXT NOT NULL,
                action_id TEXT NOT NULL,
                title TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                restored_at TEXT
            );

            CREATE TABLE IF NOT EXISTS audit_logs (
                id TEXT PRIMARY KEY,
                timestamp TEXT NOT NULL,
                module TEXT NOT NULL,
                action_id TEXT NOT NULL,
                title TEXT NOT NULL,
                risk TEXT NOT NULL,
                elevated INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                summary TEXT NOT NULL,
                before_json TEXT NOT NULL,
                after_json TEXT NOT NULL,
                snapshot_id TEXT,
                rolled_back INTEGER NOT NULL DEFAULT 0,
                error_message TEXT,
                FOREIGN KEY (snapshot_id) REFERENCES snapshots(id)
            );

            CREATE TABLE IF NOT EXISTS profiles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                actions_json TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_audit_timestamp ON audit_logs(timestamp DESC);
            CREATE INDEX IF NOT EXISTS idx_audit_module ON audit_logs(module);
            CREATE INDEX IF NOT EXISTS idx_snapshots_created ON snapshots(created_at DESC);

            INSERT OR IGNORE INTO schema_meta(key, value) VALUES ('schema_version', '1');
            "#,
        )?;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Gently checkpoints WAL and releases unused SQLite page-cache buffers back to the OS.
    pub fn shrink_memory(&self) {
        let conn = self.conn.lock();
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE); PRAGMA shrink_memory;");
    }

    pub fn get_kv(&self, key: &str) -> AppResult<Option<String>> {
        let conn = self.conn.lock();
        let val = conn
            .query_row(
                "SELECT value_json FROM kv_store WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(val)
    }

    pub fn set_kv(&self, key: &str, value_json: &str) -> AppResult<()> {
        let conn = self.conn.lock();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            r#"
            INSERT INTO kv_store(key, value_json, updated_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(key) DO UPDATE SET
                value_json = excluded.value_json,
                updated_at = excluded.updated_at
            "#,
            params![key, value_json, now],
        )?;
        Ok(())
    }

    pub fn get_settings(&self) -> AppResult<AppSettings> {
        let mut settings = match self.get_kv(SETTINGS_KEY)? {
            Some(raw) => serde_json::from_str::<AppSettings>(&raw).unwrap_or_default(),
            None => AppSettings::default(),
        };
        if !matches!(settings.theme.as_str(), "system" | "light" | "dark") {
            settings.theme = if settings.theme.eq_ignore_ascii_case("bebop") {
                "dark".to_string()
            } else {
                "system".to_string()
            };
        }
        Ok(settings)
    }

    pub fn save_settings(&self, mut settings: AppSettings) -> AppResult<AppSettings> {
        settings.elevation_ttl_secs = settings.elevation_ttl_secs.clamp(60, 1800);
        if !matches!(settings.theme.as_str(), "system" | "light" | "dark") {
            settings.theme = "system".to_string();
        }
        if !matches!(settings.glass_tint.as_str(), "dusk" | "titanium" | "warm") {
            settings.glass_tint = "dusk".to_string();
        }
        if !matches!(settings.window_backdrop.as_str(), "acrylic" | "mica" | "solid") {
            settings.window_backdrop = "acrylic".to_string();
        }
        if !matches!(settings.ui_mode.as_str(), "simple" | "expert") {
            settings.ui_mode = "simple".to_string();
        }
        // Phase 0 intentionally keeps LAN Web API disabled until explicit opt-in phase.
        settings.lan_api_enabled = false;
        if settings.lan_api_port < 1024 {
            settings.lan_api_port = 17390;
        }
        settings.update_check_interval_hours = settings.update_check_interval_hours.clamp(24, 168);
        let raw = serde_json::to_string(&settings)?;
        self.set_kv(SETTINGS_KEY, &raw)?;
        Ok(settings)
    }

    pub fn get_sandbox_note(&self) -> AppResult<String> {
        match self.get_kv(SANDBOX_NOTE_KEY)? {
            Some(raw) => Ok(serde_json::from_str(&raw).unwrap_or_default()),
            None => Ok("默认初始值（未修改）".to_string()),
        }
    }

    pub fn set_sandbox_note(&self, note: &str) -> AppResult<()> {
        let raw = serde_json::to_string(note)?;
        self.set_kv(SANDBOX_NOTE_KEY, &raw)
    }

    pub fn insert_snapshot(
        &self,
        module: &str,
        action_id: &str,
        title: &str,
        payload_json: &str,
    ) -> AppResult<SnapshotRecord> {
        let record = SnapshotRecord {
            id: Uuid::new_v4().to_string(),
            created_at: Utc::now().to_rfc3339(),
            module: module.to_string(),
            action_id: action_id.to_string(),
            title: title.to_string(),
            payload_json: payload_json.to_string(),
            restored_at: None,
        };
        let conn = self.conn.lock();
        conn.execute(
            r#"
            INSERT INTO snapshots(id, created_at, module, action_id, title, payload_json, restored_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)
            "#,
            params![
                record.id,
                record.created_at,
                record.module,
                record.action_id,
                record.title,
                record.payload_json
            ],
        )?;
        Ok(record)
    }

    pub fn get_snapshot(&self, id: &str) -> AppResult<Option<SnapshotRecord>> {
        let conn = self.conn.lock();
        let rec = conn
            .query_row(
                r#"
                SELECT id, created_at, module, action_id, title, payload_json, restored_at
                FROM snapshots WHERE id = ?1
                "#,
                params![id],
                |row| {
                    Ok(SnapshotRecord {
                        id: row.get(0)?,
                        created_at: row.get(1)?,
                        module: row.get(2)?,
                        action_id: row.get(3)?,
                        title: row.get(4)?,
                        payload_json: row.get(5)?,
                        restored_at: row.get(6)?,
                    })
                },
            )
            .optional()?;
        Ok(rec)
    }

    pub fn mark_snapshot_restored(&self, id: &str) -> AppResult<()> {
        let conn = self.conn.lock();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE snapshots SET restored_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_audit(
        &self,
        module: &str,
        action_id: &str,
        title: &str,
        risk: RiskLevel,
        elevated: bool,
        status: &str,
        summary: &str,
        before_json: &str,
        after_json: &str,
        snapshot_id: Option<&str>,
        error_message: Option<&str>,
    ) -> AppResult<AuditEntry> {
        let entry = AuditEntry {
            id: Uuid::new_v4().to_string(),
            timestamp: Utc::now().to_rfc3339(),
            module: module.to_string(),
            action_id: action_id.to_string(),
            title: title.to_string(),
            risk,
            elevated,
            status: status.to_string(),
            summary: summary.to_string(),
            before_json: before_json.to_string(),
            after_json: after_json.to_string(),
            snapshot_id: snapshot_id.map(str::to_string),
            rolled_back: false,
            error_message: error_message.map(str::to_string),
        };
        let conn = self.conn.lock();
        conn.execute(
            r#"
            INSERT INTO audit_logs(
                id, timestamp, module, action_id, title, risk, elevated,
                status, summary, before_json, after_json, snapshot_id,
                rolled_back, error_message
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0, ?13)
            "#,
            params![
                entry.id,
                entry.timestamp,
                entry.module,
                entry.action_id,
                entry.title,
                entry.risk.as_str(),
                if entry.elevated { 1 } else { 0 },
                entry.status,
                entry.summary,
                entry.before_json,
                entry.after_json,
                entry.snapshot_id,
                entry.error_message
            ],
        )?;
        Ok(entry)
    }

    pub fn get_audit(&self, id: &str) -> AppResult<Option<AuditEntry>> {
        let conn = self.conn.lock();
        let entry = conn
            .query_row(
                r#"
                SELECT id, timestamp, module, action_id, title, risk, elevated,
                       status, summary, before_json, after_json, snapshot_id,
                       rolled_back, error_message
                FROM audit_logs WHERE id = ?1
                "#,
                params![id],
                row_to_audit,
            )
            .optional()?;
        Ok(entry)
    }

    pub fn mark_audit_rolled_back(&self, id: &str) -> AppResult<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE audit_logs SET rolled_back = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn list_audits(
        &self,
        limit: usize,
        module_filter: Option<&str>,
        query: Option<&str>,
    ) -> AppResult<Vec<AuditEntry>> {
        let conn = self.conn.lock();
        let limit = limit.clamp(1, 500) as i64;
        let module_opt = module_filter
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all");
        let q_opt = query
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", s.to_lowercase()));

        let mut stmt = conn.prepare(
            r#"
            SELECT id, timestamp, module, action_id, title, risk, elevated,
                   status, summary, before_json, after_json, snapshot_id,
                   rolled_back, error_message
            FROM audit_logs
            WHERE (?1 IS NULL OR module = ?1)
              AND (?2 IS NULL
                   OR lower(title) LIKE ?2
                   OR lower(summary) LIKE ?2
                   OR lower(action_id) LIKE ?2)
            ORDER BY timestamp DESC
            LIMIT ?3
            "#,
        )?;
        let rows = stmt.query_map(params![module_opt, q_opt, limit], row_to_audit)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn stats(&self) -> AppResult<DbStats> {
        let conn = self.conn.lock();
        let audit_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM audit_logs", [], |r| r.get(0))?;
        let snapshot_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM snapshots", [], |r| r.get(0))?;
        drop(conn);

        let size_bytes = if self.path.as_os_str() == ":memory:" {
            0
        } else {
            fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0)
        };

        Ok(DbStats {
            path: self.path.display().to_string(),
            size_bytes,
            audit_count: audit_count.max(0) as u64,
            snapshot_count: snapshot_count.max(0) as u64,
        })
    }

    pub fn list_custom_profiles(&self) -> AppResult<Vec<SceneProfile>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, name, description, actions_json, created_at, updated_at FROM profiles ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let name: String = row.get(1)?;
            let description: String = row.get(2)?;
            let actions_json: String = row.get(3)?;
            let updated_at: String = row.get(5)?;
            Ok((id, name, description, actions_json, updated_at))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (id, name, description, actions_json, updated_at) = r?;
            if let Ok(mut parsed) = serde_json::from_str::<SceneProfile>(&actions_json) {
                parsed.id = id;
                parsed.name = name;
                parsed.description = description;
                parsed.builtin = false;
                parsed.updated_at = Some(updated_at);
                out.push(parsed);
            }
        }
        Ok(out)
    }

    pub fn upsert_custom_profile(&self, mut profile: SceneProfile) -> AppResult<SceneProfile> {
        let now = Utc::now().to_rfc3339();
        if profile.id.trim().is_empty() {
            profile.id = format!("custom_{}", Uuid::new_v4().simple());
        }
        profile.builtin = false;
        profile.updated_at = Some(now.clone());
        let actions_json = serde_json::to_string(&profile)?;
        let conn = self.conn.lock();
        conn.execute(
            r#"
            INSERT INTO profiles(id, name, description, actions_json, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?5)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                actions_json = excluded.actions_json,
                updated_at = excluded.updated_at
            "#,
            params![profile.id, profile.name, profile.description, actions_json, now],
        )?;
        Ok(profile)
    }

    pub fn delete_custom_profile(&self, id: &str) -> AppResult<bool> {
        let conn = self.conn.lock();
        let n = conn.execute("DELETE FROM profiles WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }
}

fn row_to_audit(row: &rusqlite::Row<'_>) -> rusqlite::Result<AuditEntry> {
    let risk_str: String = row.get(5)?;
    let elevated_int: i64 = row.get(6)?;
    let rolled_back_int: i64 = row.get(12)?;
    Ok(AuditEntry {
        id: row.get(0)?,
        timestamp: row.get(1)?,
        module: row.get(2)?,
        action_id: row.get(3)?,
        title: row.get(4)?,
        risk: RiskLevel::from_db(&risk_str),
        elevated: elevated_int != 0,
        status: row.get(7)?,
        summary: row.get(8)?,
        before_json: row.get(9)?,
        after_json: row.get(10)?,
        snapshot_id: row.get(11)?,
        rolled_back: rolled_back_int != 0,
        error_message: row.get(13)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::types::ElevationMode;

    #[test]
    fn settings_clamp_and_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        let mut s = store.get_settings().unwrap();
        assert_eq!(s.elevation_ttl_secs, 300);
        assert!(s.destroy_webview_on_close);
        assert!(s.auto_check_updates);
        assert!(s.auto_predownload_updates);
        assert_eq!(s.update_check_interval_hours, 24);

        s.elevation_ttl_secs = 99999;
        s.elevation_mode = ElevationMode::Single;
        s.lan_api_enabled = true; // must stay forced off in Phase 0
        s.theme = "dark".to_string();
        s.glass_tint = "invalid".to_string();
        s.window_backdrop = "bogus".to_string();
        s.update_check_interval_hours = 999;
        let saved = store.save_settings(s).unwrap();
        assert_eq!(saved.elevation_ttl_secs, 1800);
        assert_eq!(saved.elevation_mode, ElevationMode::Single);
        assert!(!saved.lan_api_enabled);
        assert_eq!(saved.theme, "dark");
        assert_eq!(saved.glass_tint, "dusk");
        assert_eq!(saved.window_backdrop, "acrylic");
        assert_eq!(saved.update_check_interval_hours, 168);

        // Legacy v0.1.7 JSON without glassTint / windowBackdrop / predownload fields must deserialize cleanly.
        let legacy = r#"{"theme":"dark","uiMode":"expert","closeToTray":true,"destroyWebviewOnClose":true,"elevationMode":"window","elevationTtlSecs":300,"lanApiEnabled":false,"lanApiPort":17390,"autoCheckUpdates":false}"#;
        let parsed: AppSettings = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.glass_tint, "dusk");
        assert_eq!(parsed.window_backdrop, "acrylic");
        assert_eq!(parsed.ui_mode, "expert");
        assert!(!parsed.auto_check_updates);
        assert!(parsed.auto_predownload_updates);
        assert_eq!(parsed.update_check_interval_hours, 24);

        // Removed legacy theme falls back safely to dark on read.
        store
            .set_kv(
                SETTINGS_KEY,
                r#"{"theme":"bebop","closeToTray":true,"destroyWebviewOnClose":true,"elevationMode":"window","elevationTtlSecs":300,"lanApiEnabled":false,"lanApiPort":17390}"#,
            )
            .unwrap();
        assert_eq!(store.get_settings().unwrap().theme, "dark");
    }

    #[test]
    fn audit_and_snapshot_lifecycle() {
        let store = Store::open_in_memory().unwrap();
        let snap = store
            .insert_snapshot("audit", "app.sandbox_note.set", "测试", r#"{"note":"a"}"#)
            .unwrap();
        let audit = store
            .insert_audit(
                "audit",
                "app.sandbox_note.set",
                "测试",
                RiskLevel::Safe,
                false,
                "success",
                "a -> b",
                r#"{"note":"a"}"#,
                r#"{"note":"b"}"#,
                Some(&snap.id),
                None,
            )
            .unwrap();

        let items = store.list_audits(10, Some("audit"), Some("测试")).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, audit.id);
        assert!(!items[0].rolled_back);

        store.mark_audit_rolled_back(&audit.id).unwrap();
        store.mark_snapshot_restored(&snap.id).unwrap();
        assert!(store.get_audit(&audit.id).unwrap().unwrap().rolled_back);
        assert!(store.get_snapshot(&snap.id).unwrap().unwrap().restored_at.is_some());
    }
}
