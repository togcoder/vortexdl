use crate::models::{AppSettings, TaskRecord};
use rusqlite::{params, Connection};
use std::path::Path;
use std::sync::Mutex;
use thiserror::Error;
use vortex_core::DownloadState;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("filesystem error: {0}")]
    Io(#[from] std::io::Error),
}

/// Thread-safe SQLite WAL persistence store for tasks and settings.
pub struct TaskStore {
    conn: Mutex<Connection>,
}

impl TaskStore {
    pub fn open(path: &Path) -> Result<Self, DbError> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 5000;
            ",
        )?;
        Self::init_schema(conn)
    }

    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        Self::init_schema(conn)
    }

    fn init_schema(conn: Connection) -> Result<Self, DbError> {
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                payload_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_tasks_created_at ON tasks (created_at DESC);

            CREATE TABLE IF NOT EXISTS settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                payload_json TEXT NOT NULL
            );
            ",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn upsert_task(&self, task: &TaskRecord) -> Result<(), DbError> {
        let json = serde_json::to_string(task)?;
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "
            INSERT INTO tasks (id, created_at, updated_at, payload_json)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(id) DO UPDATE SET
                updated_at = excluded.updated_at,
                payload_json = excluded.payload_json
            ",
            params![
                task.id,
                task.created_at.to_rfc3339(),
                task.updated_at.to_rfc3339(),
                json
            ],
        )?;
        Ok(())
    }

    pub fn list_tasks(&self) -> Result<Vec<TaskRecord>, DbError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM tasks ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for item in rows {
            let json = item?;
            if let Ok(task) = serde_json::from_str::<TaskRecord>(&json) {
                out.push(task);
            }
        }
        Ok(out)
    }

    pub fn get_task(&self, id: &str) -> Result<Option<TaskRecord>, DbError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare("SELECT payload_json FROM tasks WHERE id = ?1")?;
        let mut rows = stmt.query_map(params![id], |row| row.get::<_, String>(0))?;
        if let Some(row) = rows.next() {
            let json = row?;
            return Ok(Some(serde_json::from_str(&json)?));
        }
        Ok(None)
    }

    pub fn delete_task(&self, id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Converts tasks that were active when the app crashed/closed into `Paused`
    /// and returns their IDs so the manager can optionally auto-resume them.
    pub fn mark_interrupted_tasks_paused(&self) -> Result<Vec<String>, DbError> {
        let mut tasks = self.list_tasks()?;
        let mut interrupted_ids = Vec::new();
        for task in &mut tasks {
            if matches!(
                task.state,
                DownloadState::Queued
                    | DownloadState::Probing
                    | DownloadState::Downloading
                    | DownloadState::WaitingForNetwork { .. }
                    | DownloadState::Verifying
            ) {
                task.state = DownloadState::Paused;
                task.speed_bps = 0;
                task.active_connections = 0;
                task.updated_at = chrono::Utc::now();
                interrupted_ids.push(task.id.clone());
                self.upsert_task(task)?;
            }
        }
        Ok(interrupted_ids)
    }

    pub fn load_settings(&self) -> Result<AppSettings, DbError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare("SELECT payload_json FROM settings WHERE id = 1")?;
        let mut rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        if let Some(row) = rows.next() {
            let json = row?;
            if let Ok(settings) = serde_json::from_str::<AppSettings>(&json) {
                return Ok(settings);
            }
        }
        Ok(AppSettings::default())
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), DbError> {
        let json = serde_json::to_string(settings)?;
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "
            INSERT INTO settings (id, payload_json)
            VALUES (1, ?1)
            ON CONFLICT(id) DO UPDATE SET payload_json = excluded.payload_json
            ",
            params![json],
        )?;
        Ok(())
    }
}
