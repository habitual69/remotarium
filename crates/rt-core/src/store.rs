//! Job history and settings, in SQLite.
use crate::jobs::{Job, JobId};
use rusqlite::{Connection, OptionalExtension, params};
use std::{path::Path, sync::Mutex};

const VERSION: i64 = 1;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("this data was saved by a newer version of Remotarium")]
    Newer,
    #[error("could not read saved data: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("could not read saved data: {0}")]
    Json(#[from] serde_json::Error),
}

pub struct Store(Mutex<Connection>);

impl Store {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::prepare(Connection::open(path)?)
    }
    pub fn in_memory() -> Result<Self, StoreError> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut db: Connection) -> Result<Self, StoreError> {
        db.pragma_update(None, "journal_mode", "WAL")?;
        let found: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if found > VERSION {
            return Err(StoreError::Newer);
        }
        if found < 1 {
            let tx = db.transaction()?;
            tx.execute_batch(
                "CREATE TABLE jobs (id INTEGER PRIMARY KEY AUTOINCREMENT, data TEXT NOT NULL);
                 CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 PRAGMA user_version = 1;",
            )?;
            tx.commit()?;
        }
        Ok(Self(Mutex::new(db)))
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn new_job_id(&self) -> Result<JobId, StoreError> {
        let db = self.db();
        db.execute("INSERT INTO jobs (data) VALUES ('')", [])?;
        Ok(db.last_insert_rowid())
    }
    pub fn save_job(&self, job: &Job) -> Result<(), StoreError> {
        let data = serde_json::to_string(job)?;
        let sql = "INSERT INTO jobs (id, data) VALUES (?1, ?2)
                   ON CONFLICT (id) DO UPDATE SET data = ?2";
        self.db().execute(sql, params![job.id, data])?;
        Ok(())
    }
    pub fn delete_job(&self, id: JobId) -> Result<(), StoreError> {
        self.db().execute("DELETE FROM jobs WHERE id = ?1", [id])?;
        Ok(())
    }
    /// Newest first. Entries that cannot be read are skipped, not deleted.
    pub fn recent_jobs(&self, limit: u32) -> Result<Vec<Job>, StoreError> {
        let db = self.db();
        let mut q = db.prepare("SELECT data FROM jobs ORDER BY id DESC LIMIT ?1")?;
        let rows = q.query_map([limit], |r| r.get::<_, String>(0))?;
        let data = rows.collect::<Result<Vec<_>, _>>()?;
        Ok(data
            .iter()
            .filter_map(|d| serde_json::from_str(d).ok())
            .collect())
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, StoreError> {
        let sql = "SELECT value FROM settings WHERE key = ?1";
        Ok(self.db().query_row(sql, [key], |r| r.get(0)).optional()?)
    }
    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<(), StoreError> {
        let db = self.db();
        match value {
            Some(v) => db.execute(
                "INSERT INTO settings VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2",
                [key, v],
            )?,
            None => db.execute("DELETE FROM settings WHERE key = ?1", [key])?,
        };
        Ok(())
    }
}
