//! Job history, saved tasks, mounts, shares and settings, in SQLite.
#[cfg(not(target_os = "android"))]
use crate::downloads::{Download, DownloadId};
use crate::{
    jobs::{Job, JobId},
    mounts::{MountId, MountSpec},
    shares::{ShareId, ShareSpec},
    tally::Day,
    tasks::{LastRun, Task, TaskId},
};
use jiff::{civil::Date, tz::TimeZone};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{path::Path, sync::Mutex};

const VERSION: i64 = 3;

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

fn version(db: &Connection) -> Result<i64, StoreError> {
    Ok(db.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

fn add_day(db: &Connection, d: &Day) -> Result<(), StoreError> {
    let sql = "INSERT INTO days VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
               ON CONFLICT (day) DO UPDATE SET bytes = bytes + ?2, sent = sent + ?3,
               received = received + ?4, files = files + ?5, done = done + ?6,
               failed = failed + ?7";
    let day = d.date.to_string();
    let values = params![day, d.bytes, d.sent, d.received, d.files, d.done, d.failed];
    db.execute(sql, values)?;
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let db = Connection::open(path)?;
        let found = version(&db)?;
        if (1..VERSION).contains(&found) {
            let mut name = path.file_stem().unwrap_or_default().to_owned();
            name.push(format!("-v{found}.db"));
            let copy = path.with_file_name(name);
            // An older copy is from an upgrade that was cut off, and just as good.
            if !copy.exists() {
                db.execute("VACUUM INTO ?1", [copy.to_string_lossy()])?;
            }
        }
        Self::prepare(db)
    }
    pub fn in_memory() -> Result<Self, StoreError> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut db: Connection) -> Result<Self, StoreError> {
        db.pragma_update(None, "journal_mode", "WAL")?;
        let found = version(&db)?;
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
        if found < 2 {
            let tx = db.transaction()?;
            tx.execute_batch(
                "CREATE TABLE tasks (id INTEGER PRIMARY KEY AUTOINCREMENT, data TEXT NOT NULL);
                 CREATE TABLE mounts (id INTEGER PRIMARY KEY AUTOINCREMENT, data TEXT NOT NULL);
                 PRAGMA user_version = 2;",
            )?;
            tx.commit()?;
        }
        if found < 3 {
            let tx = db.transaction()?;
            tx.execute_batch(
                "CREATE TABLE shares (id INTEGER PRIMARY KEY AUTOINCREMENT, data TEXT NOT NULL);
                 PRAGMA user_version = 3;",
            )?;
            tx.commit()?;
        }
        let this = Self(Mutex::new(db));
        this.prepare_days()?;
        Ok(this)
    }

    /// Without a new version number, because older versions work well beside these tables.
    fn prepare_days(&self) -> Result<(), StoreError> {
        self.db().execute_batch(
            "CREATE TABLE IF NOT EXISTS traffic (day TEXT PRIMARY KEY, sent INTEGER NOT NULL,
                received INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS downloads (id INTEGER PRIMARY KEY AUTOINCREMENT,
                data TEXT NOT NULL);",
        )?;
        let sql = "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = 'days'";
        if self.db().query_row(sql, [], |r| r.get::<_, i64>(0))? > 0 {
            return Ok(());
        }
        let zone = TimeZone::try_system().unwrap_or(TimeZone::UTC);
        let history = self.recent_jobs(u32::MAX)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE days (day TEXT PRIMARY KEY, bytes INTEGER NOT NULL,
                sent INTEGER NOT NULL, received INTEGER NOT NULL, files INTEGER NOT NULL,
                done INTEGER NOT NULL, failed INTEGER NOT NULL);",
        )?;
        for day in history.iter().filter_map(|j| Day::of(j, &zone)) {
            add_day(&tx, &day)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Counts what was read and written without a job.
    pub fn add_traffic(&self, day: Date, sent: i64, received: i64) -> Result<(), StoreError> {
        let sql = "INSERT INTO traffic VALUES (?1, ?2, ?3) ON CONFLICT (day)
                   DO UPDATE SET sent = sent + ?2, received = received + ?3";
        let values = params![day.to_string(), sent, received];
        self.db().execute(sql, values)?;
        Ok(())
    }
    pub fn add_day(&self, day: &Day) -> Result<(), StoreError> {
        add_day(&self.db(), day)
    }
    /// From this day on, oldest first. Days without transfers are left out.
    pub fn days(&self, from: Date) -> Result<Vec<Day>, StoreError> {
        let db = self.db();
        let mut q = db.prepare(
            "SELECT day, sum(bytes), sum(sent), sum(received), sum(files), sum(done),
                    sum(failed), sum(opened)
             FROM (SELECT *, 0 AS opened FROM days
                   UNION ALL SELECT day, 0, sent, received, 0, 0, 0, received FROM traffic)
             WHERE day >= ?1 GROUP BY day ORDER BY day",
        )?;
        let rows = q.query_map([from.to_string()], |r| {
            let date = r.get::<_, String>(0)?;
            Ok(date.parse().ok().map(|date| {
                Ok::<_, rusqlite::Error>(Day {
                    date,
                    bytes: r.get(1)?,
                    sent: r.get(2)?,
                    received: r.get(3)?,
                    files: r.get(4)?,
                    done: r.get(5)?,
                    failed: r.get(6)?,
                    opened: r.get(7)?,
                })
            }))
        })?;
        let mut days = vec![];
        for day in rows {
            days.extend(day?.transpose()?);
        }
        Ok(days)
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
    /// Keeps only the newest ones.
    pub fn forget_old_jobs(&self, keep: u32) -> Result<(), StoreError> {
        let sql =
            "DELETE FROM jobs WHERE id NOT IN (SELECT id FROM jobs ORDER BY id DESC LIMIT ?1)";
        self.db().execute(sql, [keep])?;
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

    /// In the order they were made. Entries that cannot be read are skipped, not deleted.
    pub fn tasks(&self) -> Result<Vec<Task>, StoreError> {
        let read = |(id, task): (_, Task)| Task { id, ..task };
        Ok(self.all("tasks")?.into_iter().map(read).collect())
    }
    /// Adds the task if its `id` is 0. Returns the id.
    pub fn save_task(&self, task: &Task) -> Result<TaskId, StoreError> {
        if task.id == 0 {
            return self.put("tasks", 0, task);
        }
        // It may have run while it was edited.
        let mut task = task.clone();
        let old = self.tasks()?.into_iter().find(|t| t.id == task.id);
        if let Some(old) = old {
            task.last_run = old.last_run;
            if let (Some(new), Some(old)) = (&mut task.schedule, old.schedule) {
                new.seen = new.seen.max(old.seen);
                new.keep_known(old);
            }
        }
        self.put("tasks", task.id, &task)
    }
    pub fn delete_task(&self, id: TaskId) -> Result<(), StoreError> {
        self.remove("tasks", id)
    }
    /// Notes how a task ended. Does nothing if the task was deleted meanwhile.
    pub fn task_ran(&self, id: TaskId, run: &LastRun) -> Result<(), StoreError> {
        let sql = "UPDATE tasks SET data = json_set(data, '$.last_run', json(?2)) WHERE id = ?1";
        let run = serde_json::to_string(run)?;
        self.db().execute(sql, params![id, run])?;
        Ok(())
    }

    /// Notes that a schedule has dealt with everything up to this time.
    pub(crate) fn task_seen(&self, id: TaskId, at: i64) -> Result<(), StoreError> {
        let sql = "UPDATE tasks SET data = json_set(data, '$.schedule.seen', ?2) WHERE id = ?1";
        self.db().execute(sql, params![id, at])?;
        Ok(())
    }

    /// Notes which files a task that runs on changes has dealt with.
    #[cfg(not(target_os = "android"))]
    pub(crate) fn task_known(&self, id: TaskId, files: &str) -> Result<(), StoreError> {
        let sql = "UPDATE tasks SET data = json_set(data, '$.schedule.known', ?2) WHERE id = ?1";
        self.db().execute(sql, params![id, files])?;
        Ok(())
    }

    pub fn mounts(&self) -> Result<Vec<MountSpec>, StoreError> {
        let read = |(id, spec): (_, MountSpec)| MountSpec { id, ..spec };
        Ok(self.all("mounts")?.into_iter().map(read).collect())
    }
    /// Adds the mount if its `id` is 0. Returns the id.
    pub fn save_mount(&self, spec: &MountSpec) -> Result<MountId, StoreError> {
        self.put("mounts", spec.id, spec)
    }
    pub fn delete_mount(&self, id: MountId) -> Result<(), StoreError> {
        self.remove("mounts", id)
    }

    pub fn shares(&self) -> Result<Vec<ShareSpec>, StoreError> {
        let read = |(id, spec): (_, ShareSpec)| ShareSpec { id, ..spec };
        Ok(self.all("shares")?.into_iter().map(read).collect())
    }
    /// Adds the share if its `id` is 0. Returns the id.
    pub fn save_share(&self, spec: &ShareSpec) -> Result<ShareId, StoreError> {
        self.put("shares", spec.id, spec)
    }
    pub fn delete_share(&self, id: ShareId) -> Result<(), StoreError> {
        self.remove("shares", id)
    }

    /// In the order they were added.
    #[cfg(not(target_os = "android"))]
    pub fn downloads(&self) -> Result<Vec<Download>, StoreError> {
        let read = |(id, mut d): (_, Download)| {
            d.id = id;
            d
        };
        Ok(self.all("downloads")?.into_iter().map(read).collect())
    }
    /// Adds the download if its `id` is 0. Returns the id.
    #[cfg(not(target_os = "android"))]
    pub fn save_download(&self, d: &Download) -> Result<DownloadId, StoreError> {
        self.put("downloads", d.id, d)
    }
    #[cfg(not(target_os = "android"))]
    pub fn delete_download(&self, id: DownloadId) -> Result<(), StoreError> {
        self.remove("downloads", id)
    }

    fn all<T: DeserializeOwned>(&self, table: &str) -> Result<Vec<(i64, T)>, StoreError> {
        let db = self.db();
        let mut q = db.prepare(&format!("SELECT id, data FROM {table} ORDER BY id"))?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        let rows = rows.collect::<Result<Vec<_>, _>>()?;
        let read = |(id, data): (i64, String)| Some((id, serde_json::from_str(&data).ok()?));
        Ok(rows.into_iter().filter_map(read).collect())
    }
    fn put(&self, table: &str, id: i64, value: &impl Serialize) -> Result<i64, StoreError> {
        let data = serde_json::to_string(value)?;
        let db = self.db();
        if id == 0 {
            db.execute(&format!("INSERT INTO {table} (data) VALUES (?1)"), [data])?;
            return Ok(db.last_insert_rowid());
        }
        let sql = format!("UPDATE {table} SET data = ?2 WHERE id = ?1");
        db.execute(&sql, params![id, data])?;
        Ok(id)
    }
    fn remove(&self, table: &str, id: i64) -> Result<(), StoreError> {
        let sql = format!("DELETE FROM {table} WHERE id = ?1");
        self.db().execute(&sql, [id])?;
        Ok(())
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
