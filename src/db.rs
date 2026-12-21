//! SQLite storage for tasks.

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, Row, params};

/// Bumped whenever the schema changes; stored in `PRAGMA user_version`.
const SCHEMA_VERSION: i64 = 1;

/// Timestamps are stored as unix milliseconds (UTC) and formatted in local
/// time by SQLite, so no date crate is needed.
const TASK_COLUMNS: &str = "id, title, description,
    strftime('%Y-%m-%d %H:%M', created_at / 1000, 'unixepoch', 'localtime'),
    strftime('%Y-%m-%d %H:%M', completed_at / 1000, 'unixepoch', 'localtime')";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub description: String,
    /// Creation time in local time, formatted for display.
    pub created: String,
    /// Completion time in local time; `None` while the task is open.
    pub completed: Option<String>,
}

pub struct Store {
    conn: Connection,
    last_timestamp: Cell<i64>,
}

impl Store {
    /// Opens (and if needed creates) the database file at `path`.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)
                .with_context(|| format!("cannot create directory {}", dir.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("cannot open database {}", path.display()))?;
        // Wait instead of failing when a second running instance holds the lock.
        conn.busy_timeout(Duration::from_secs(5))?;
        // WAL lets another instance keep reading while this one writes.
        conn.pragma_update(None, "journal_mode", "WAL")
            .with_context(|| format!("{} is not a usable database", path.display()))?;
        Self::init(conn).with_context(|| format!("cannot use database {}", path.display()))
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            bail!("the database was created by a newer version of termido");
        }
        if version < 1 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE tasks (
                     id           INTEGER PRIMARY KEY,
                     title        TEXT    NOT NULL,
                     description  TEXT    NOT NULL DEFAULT '',
                     position     INTEGER NOT NULL,
                     created_at   INTEGER NOT NULL,
                     updated_at   INTEGER NOT NULL,
                     completed_at INTEGER
                 );
                 CREATE INDEX tasks_open ON tasks (position DESC) WHERE completed_at IS NULL;
                 CREATE INDEX tasks_done ON tasks (completed_at DESC) WHERE completed_at IS NOT NULL;
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        Ok(Self {
            conn,
            last_timestamp: Cell::new(0),
        })
    }

    /// Current time in unix milliseconds, strictly increasing within this
    /// process so that two actions in the same millisecond keep their order.
    fn now(&self) -> i64 {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let now = wall.max(self.last_timestamp.get() + 1);
        self.last_timestamp.set(now);
        now
    }

    /// Open tasks in display order: manual order, newest on top by default.
    pub fn list_open(&self) -> Result<Vec<Task>> {
        self.list("completed_at IS NULL ORDER BY position DESC, id DESC")
    }

    /// Completed tasks, most recently completed first.
    pub fn list_done(&self) -> Result<Vec<Task>> {
        self.list("completed_at IS NOT NULL ORDER BY completed_at DESC, id DESC")
    }

    fn list(&self, filter_and_order: &str) -> Result<Vec<Task>> {
        let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE {filter_and_order}");
        let mut statement = self.conn.prepare_cached(&sql)?;
        let tasks = statement
            .query_map([], task_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(tasks)
    }

    /// Adds a task at the top of the open list and returns its id.
    pub fn insert(&self, title: &str, description: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO tasks (title, description, position, created_at, updated_at)
             VALUES (?1, ?2, (SELECT COALESCE(MAX(position), 0) + 1 FROM tasks), ?3, ?3)",
            params![title, description, self.now()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update(&self, id: i64, title: &str, description: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET title = ?1, description = ?2, updated_at = ?3 WHERE id = ?4",
            params![title, description, self.now(), id],
        )?;
        Ok(())
    }

    /// Marks an open task as completed, which moves it to History.
    pub fn set_done(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET completed_at = ?1, updated_at = ?1
             WHERE id = ?2 AND completed_at IS NULL",
            params![self.now(), id],
        )?;
        Ok(())
    }

    /// Moves a completed task back to the top of the open list.
    pub fn reopen(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks
             SET completed_at = NULL,
                 position = (SELECT COALESCE(MAX(position), 0) + 1 FROM tasks),
                 updated_at = ?1
             WHERE id = ?2 AND completed_at IS NOT NULL",
            params![self.now(), id],
        )?;
        Ok(())
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Stores a new manual order. `ids` lists the open tasks from top to bottom.
    pub fn save_order(&self, ids: &[i64]) -> Result<()> {
        let transaction = self.conn.unchecked_transaction()?;
        {
            let mut statement =
                transaction.prepare_cached("UPDATE tasks SET position = ?1 WHERE id = ?2")?;
            // A task added by another instance meanwhile has MAX(position) + 1
            // and keeps its place on top, so start numbering below that.
            for (index, id) in ids.iter().enumerate() {
                statement.execute(params![(ids.len() - index) as i64, id])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }
}

fn task_from_row(row: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: row.get(0)?,
        title: row.get(1)?,
        description: row.get(2)?,
        created: row.get(3)?,
        completed: row.get(4)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(tasks: &[Task]) -> Vec<&str> {
        tasks.iter().map(|t| t.title.as_str()).collect()
    }

    fn store_with(names: &[&str]) -> (Store, Vec<i64>) {
        let store = Store::open_in_memory().unwrap();
        let ids = names
            .iter()
            .map(|name| store.insert(name, "").unwrap())
            .collect();
        (store, ids)
    }

    #[test]
    fn new_tasks_land_on_top() {
        let (store, _) = store_with(&["first", "second", "third"]);
        let open = store.list_open().unwrap();
        assert_eq!(titles(&open), ["third", "second", "first"]);
    }

    #[test]
    fn insert_stores_fields_and_a_display_date() {
        let store = Store::open_in_memory().unwrap();
        let id = store.insert("Buy milk", "Two liters\nOrganic").unwrap();
        let open = store.list_open().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, id);
        assert_eq!(open[0].title, "Buy milk");
        assert_eq!(open[0].description, "Two liters\nOrganic");
        assert_eq!(open[0].completed, None);
        // "YYYY-MM-DD HH:MM"
        assert_eq!(open[0].created.len(), 16);
        assert!(open[0].created.starts_with("20"));
    }

    #[test]
    fn update_changes_title_and_description() {
        let (store, ids) = store_with(&["old"]);
        store.update(ids[0], "new", "details").unwrap();
        let open = store.list_open().unwrap();
        assert_eq!(open[0].title, "new");
        assert_eq!(open[0].description, "details");
    }

    #[test]
    fn done_moves_task_to_history_newest_completion_first() {
        let (store, ids) = store_with(&["a", "b", "c"]);
        store.set_done(ids[0]).unwrap();
        store.set_done(ids[2]).unwrap();
        assert_eq!(titles(&store.list_open().unwrap()), ["b"]);
        let done = store.list_done().unwrap();
        assert_eq!(titles(&done), ["c", "a"]);
        assert!(done[0].completed.is_some());
    }

    #[test]
    fn reopen_returns_task_to_the_top() {
        let (store, ids) = store_with(&["a", "b", "c"]);
        store.set_done(ids[0]).unwrap();
        store.reopen(ids[0]).unwrap();
        assert_eq!(titles(&store.list_open().unwrap()), ["a", "c", "b"]);
        assert!(store.list_done().unwrap().is_empty());
    }

    #[test]
    fn delete_removes_from_either_list() {
        let (store, ids) = store_with(&["a", "b"]);
        store.set_done(ids[1]).unwrap();
        store.delete(ids[0]).unwrap();
        store.delete(ids[1]).unwrap();
        assert!(store.list_open().unwrap().is_empty());
        assert!(store.list_done().unwrap().is_empty());
    }

    #[test]
    fn save_order_is_kept_and_new_tasks_still_go_on_top() {
        let (store, ids) = store_with(&["a", "b", "c"]);
        // Display order is c, b, a. Move "a" to the top.
        store.save_order(&[ids[0], ids[2], ids[1]]).unwrap();
        assert_eq!(titles(&store.list_open().unwrap()), ["a", "c", "b"]);
        store.insert("d", "").unwrap();
        assert_eq!(titles(&store.list_open().unwrap()), ["d", "a", "c", "b"]);
    }

    #[test]
    fn data_and_order_survive_reopening_the_file() {
        let dir = std::env::temp_dir().join(format!("termido-test-{}", std::process::id()));
        let path = dir.join("nested").join("tasks.db");
        {
            let store = Store::open(&path).unwrap();
            let a = store.insert("a", "").unwrap();
            let b = store.insert("b", "").unwrap();
            let c = store.insert("c", "").unwrap();
            store.save_order(&[a, b, c]).unwrap();
            store.set_done(b).unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(titles(&store.list_open().unwrap()), ["a", "c"]);
        assert_eq!(titles(&store.list_done().unwrap()), ["b"]);
        drop(store);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_a_database_from_a_newer_version() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        assert!(Store::init(conn).is_err());
    }
}
