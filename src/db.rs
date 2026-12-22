//! SQLite storage for projects and their tasks.

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, Row, params};

/// Bumped whenever the schema changes; stored in `PRAGMA user_version`.
const SCHEMA_VERSION: i64 = 2;

/// Name of the project that receives the tasks of a database from before
/// projects existed, and the fallback name for the first project.
pub const DEFAULT_PROJECT: &str = "Default";

/// Longest allowed project name, in characters.
pub const MAX_PROJECT_NAME: usize = 40;

/// Version 1: a single flat list of tasks.
const SCHEMA_1: &str = "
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
    PRAGMA user_version = 1;";

/// Version 2: tasks belong to a project. SQLite cannot add a NOT NULL foreign
/// key column to an existing table, so the table is rebuilt. Every existing
/// task goes to the one project that the migration created just before.
const SCHEMA_2_TASKS: &str = "
    CREATE TABLE tasks_new (
        id           INTEGER PRIMARY KEY,
        project_id   INTEGER NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
        title        TEXT    NOT NULL,
        description  TEXT    NOT NULL DEFAULT '',
        position     INTEGER NOT NULL,
        created_at   INTEGER NOT NULL,
        updated_at   INTEGER NOT NULL,
        completed_at INTEGER
    );
    INSERT INTO tasks_new
        (id, project_id, title, description, position, created_at, updated_at, completed_at)
        SELECT id, (SELECT id FROM projects LIMIT 1),
               title, description, position, created_at, updated_at, completed_at
        FROM tasks;
    DROP TABLE tasks;
    ALTER TABLE tasks_new RENAME TO tasks;
    CREATE INDEX tasks_open ON tasks (project_id, position DESC) WHERE completed_at IS NULL;
    CREATE INDEX tasks_done ON tasks (project_id, completed_at DESC)
        WHERE completed_at IS NOT NULL;
    PRAGMA user_version = 2;";

/// Timestamps are stored as unix milliseconds (UTC) and formatted in local
/// time by SQLite, so no date crate is needed.
const TASK_COLUMNS: &str = "tasks.id, tasks.project_id, tasks.title, tasks.description,
    strftime('%Y-%m-%d %H:%M', tasks.created_at / 1000, 'unixepoch', 'localtime'),
    strftime('%Y-%m-%d %H:%M', tasks.completed_at / 1000, 'unixepoch', 'localtime')";

/// The position of a task that enters an open list: below every other task.
/// Always negative, and so also below the numbers that `save_order` hands out.
const BOTTOM: &str = "(SELECT MIN(COALESCE(MIN(position), 0), 0) - 1 FROM tasks)";

const PROJECT_COLUMNS: &str = "projects.id, projects.name,
    (SELECT COUNT(*) FROM tasks WHERE project_id = projects.id AND completed_at IS NULL),
    (SELECT COUNT(*) FROM tasks WHERE project_id = projects.id AND completed_at IS NOT NULL)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: i64,
    pub project_id: i64,
    pub title: String,
    pub description: String,
    /// Creation time in local time, formatted for display.
    pub created: String,
    /// Completion time in local time; `None` while the task is open.
    pub completed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub id: i64,
    pub name: String,
    /// Number of open tasks.
    pub open: usize,
    /// Number of completed tasks.
    pub done: usize,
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

    /// Brings the schema up to date, one version at a time.
    fn init(conn: Connection) -> Result<Self> {
        // Removing a project removes its tasks through the foreign key.
        conn.pragma_update(None, "foreign_keys", true)?;
        let store = Self {
            conn,
            last_timestamp: Cell::new(0),
        };
        let version: i64 = store
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            bail!("the database was created by a newer version of termido");
        }
        if version < 1 {
            let transaction = store.conn.unchecked_transaction()?;
            transaction.execute_batch(SCHEMA_1)?;
            transaction.commit()?;
        }
        if version < 2 {
            let now = store.now();
            let transaction = store.conn.unchecked_transaction()?;
            transaction.execute_batch(
                "CREATE TABLE projects (
                     id           INTEGER PRIMARY KEY,
                     name         TEXT    NOT NULL UNIQUE COLLATE NOCASE,
                     created_at   INTEGER NOT NULL,
                     last_used_at INTEGER NOT NULL
                 );",
            )?;
            // Only a database that already holds tasks gets a project here; an
            // empty one is left for the first-start question.
            transaction.execute(
                "INSERT INTO projects (name, created_at, last_used_at)
                 SELECT ?1, ?2, ?2 WHERE EXISTS (SELECT 1 FROM tasks)",
                params![DEFAULT_PROJECT, now],
            )?;
            transaction.execute_batch(SCHEMA_2_TASKS)?;
            transaction.commit()?;
        }
        Ok(store)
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

    // ---- projects ----

    /// All projects with their task counts, sorted by name.
    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let mut projects = self.projects("")?;
        // Sorted here because SQLite's own case folding only knows a-z.
        projects.sort_by_cached_key(|project| (project.name.to_lowercase(), project.id));
        Ok(projects)
    }

    /// The project that was opened most recently, if there is any project.
    pub fn current_project(&self) -> Result<Option<Project>> {
        let mut projects =
            self.projects("ORDER BY projects.last_used_at DESC, projects.id DESC LIMIT 1")?;
        Ok(projects.pop())
    }

    fn projects(&self, order: &str) -> Result<Vec<Project>> {
        let sql = format!("SELECT {PROJECT_COLUMNS} FROM projects {order}");
        let mut statement = self.conn.prepare_cached(&sql)?;
        let projects = statement
            .query_map([], project_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(projects)
    }

    /// Remembers `id` as the project to open on the next start.
    pub fn set_current_project(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE projects SET last_used_at = ?1 WHERE id = ?2",
            params![self.now(), id],
        )?;
        Ok(())
    }

    /// Finds a project by name, ignoring case.
    pub fn project_by_name(&self, name: &str) -> Result<Option<Project>> {
        let wanted = normalized(name).to_lowercase();
        let found = self
            .list_projects()?
            .into_iter()
            .find(|project| project.name.to_lowercase() == wanted);
        Ok(found)
    }

    /// Creates a project and returns its id. It does not become the current
    /// project until it is opened.
    pub fn create_project(&self, name: &str) -> Result<i64> {
        let name = self.checked_project_name(name, None)?;
        self.conn.execute(
            "INSERT INTO projects (name, created_at, last_used_at) VALUES (?1, ?2, 0)",
            params![name, self.now()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn rename_project(&self, id: i64, name: &str) -> Result<()> {
        let name = self.checked_project_name(name, Some(id))?;
        self.conn.execute(
            "UPDATE projects SET name = ?1 WHERE id = ?2",
            params![name, id],
        )?;
        Ok(())
    }

    /// Trims `name` and applies the naming rules. `own_id` is the project
    /// being renamed, which may keep (or change the case of) its own name.
    fn checked_project_name(&self, name: &str, own_id: Option<i64>) -> Result<String> {
        let name = normalized(name);
        if name.is_empty() {
            bail!("A project needs a name");
        }
        if name.chars().count() > MAX_PROJECT_NAME {
            bail!("A project name can be at most {MAX_PROJECT_NAME} characters");
        }
        // Compared here and not only by the database, whose NOCASE rule
        // knows the letters a-z but not, say, ö and Ö.
        if let Some(existing) = self.project_by_name(&name)?
            && Some(existing.id) != own_id
        {
            bail!("There is already a project named \"{}\"", existing.name);
        }
        Ok(name)
    }

    /// Removes a project together with all of its tasks.
    pub fn delete_project(&self, id: i64) -> Result<()> {
        let others: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM projects WHERE id <> ?1",
            params![id],
            |row| row.get(0),
        )?;
        if others == 0 {
            bail!("The last project cannot be removed");
        }
        self.conn
            .execute("DELETE FROM projects WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ---- tasks ----

    /// Open tasks of a project in display order: manual order, newest at
    /// the bottom by default.
    pub fn list_open(&self, project_id: i64) -> Result<Vec<Task>> {
        self.list(
            project_id,
            "completed_at IS NULL ORDER BY position DESC, id DESC",
        )
    }

    /// Completed tasks of a project, most recently completed first.
    pub fn list_done(&self, project_id: i64) -> Result<Vec<Task>> {
        self.list(
            project_id,
            "completed_at IS NOT NULL ORDER BY completed_at DESC, id DESC",
        )
    }

    fn list(&self, project_id: i64, filter_and_order: &str) -> Result<Vec<Task>> {
        let sql = format!(
            "SELECT {TASK_COLUMNS} FROM tasks WHERE project_id = ?1 AND {filter_and_order}"
        );
        let mut statement = self.conn.prepare_cached(&sql)?;
        let tasks = statement
            .query_map(params![project_id], task_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(tasks)
    }

    /// The most recently created open tasks across all projects, newest
    /// first, each with the name of its project. `None` returns all of them.
    pub fn list_latest_open(&self, limit: Option<usize>) -> Result<Vec<(String, Task)>> {
        let sql = format!(
            "SELECT {TASK_COLUMNS}, projects.name
             FROM tasks JOIN projects ON projects.id = tasks.project_id
             WHERE tasks.completed_at IS NULL
             ORDER BY tasks.created_at DESC, tasks.id DESC
             LIMIT ?1"
        );
        // SQLite reads a negative limit as "no limit".
        let limit = limit.map_or(-1, |n| i64::try_from(n).unwrap_or(i64::MAX));
        let mut statement = self.conn.prepare_cached(&sql)?;
        let tasks = statement
            .query_map(params![limit], |row| {
                Ok((row.get::<_, String>(6)?, task_from_row(row)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(tasks)
    }

    /// Adds a task at the bottom of a project's open list and returns its id.
    pub fn insert(&self, project_id: i64, title: &str, description: &str) -> Result<i64> {
        self.conn.execute(
            &format!(
                "INSERT INTO tasks
                     (project_id, title, description, position, created_at, updated_at)
                 VALUES (?1, ?2, ?3, {BOTTOM}, ?4, ?4)"
            ),
            params![project_id, title, description, self.now()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Saves a task's text and project. A task that changes project lands at
    /// the bottom of its new project; otherwise it keeps its place.
    pub fn update(&self, id: i64, title: &str, description: &str, project_id: i64) -> Result<()> {
        self.conn.execute(
            &format!(
                "UPDATE tasks
                 SET title = ?1,
                     description = ?2,
                     updated_at = ?3,
                     position = CASE WHEN project_id = ?5 THEN position ELSE {BOTTOM} END,
                     project_id = ?5
                 WHERE id = ?4"
            ),
            params![title, description, self.now(), id, project_id],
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

    /// Moves a completed task back to the bottom of the open list.
    pub fn reopen(&self, id: i64) -> Result<()> {
        self.conn.execute(
            &format!(
                "UPDATE tasks
                 SET completed_at = NULL,
                     position = {BOTTOM},
                     updated_at = ?1
                 WHERE id = ?2 AND completed_at IS NOT NULL"
            ),
            params![self.now(), id],
        )?;
        Ok(())
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Stores a new manual order. `ids` lists one project's open tasks from
    /// top to bottom.
    pub fn save_order(&self, ids: &[i64]) -> Result<()> {
        let transaction = self.conn.unchecked_transaction()?;
        {
            let mut statement =
                transaction.prepare_cached("UPDATE tasks SET position = ?1 WHERE id = ?2")?;
            // Positions only order tasks within a project. A task added
            // meanwhile has a negative position (see BOTTOM), which is below
            // these numbers, so it keeps its place at the bottom.
            for (index, id) in ids.iter().enumerate() {
                statement.execute(params![(ids.len() - index) as i64, id])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }
}

/// A project name as it is stored: one line, single spaces, no outer spaces.
fn normalized(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn task_from_row(row: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: row.get(0)?,
        project_id: row.get(1)?,
        title: row.get(2)?,
        description: row.get(3)?,
        created: row.get(4)?,
        completed: row.get(5)?,
    })
}

fn project_from_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        open: row.get::<_, i64>(2)? as usize,
        done: row.get::<_, i64>(3)? as usize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(tasks: &[Task]) -> Vec<&str> {
        tasks.iter().map(|t| t.title.as_str()).collect()
    }

    fn names(projects: &[Project]) -> Vec<&str> {
        projects.iter().map(|p| p.name.as_str()).collect()
    }

    /// A store with one project holding `titles`, inserted in that order.
    fn store_with(titles: &[&str]) -> (Store, i64, Vec<i64>) {
        let store = Store::open_in_memory().unwrap();
        let project = store.create_project("Work").unwrap();
        let ids = titles
            .iter()
            .map(|title| store.insert(project, title, "").unwrap())
            .collect();
        (store, project, ids)
    }

    /// A connection holding a version-1 database, as termido 0.1.0 left it.
    fn version_1_database(tasks: &[(&str, i64, Option<i64>)]) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA_1).unwrap();
        for (title, position, completed_at) in tasks {
            conn.execute(
                "INSERT INTO tasks (title, description, position, created_at, updated_at,
                                    completed_at)
                 VALUES (?1, 'note', ?2, 1000, 1000, ?3)",
                params![title, position, completed_at],
            )
            .unwrap();
        }
        conn
    }

    // ---- tasks ----

    #[test]
    fn new_tasks_land_at_the_bottom() {
        let (store, project, _) = store_with(&["first", "second", "third"]);
        let open = store.list_open(project).unwrap();
        assert_eq!(titles(&open), ["first", "second", "third"]);
    }

    #[test]
    fn insert_stores_fields_and_a_display_date() {
        let (store, project, _) = store_with(&[]);
        let id = store
            .insert(project, "Buy milk", "Two liters\nOrganic")
            .unwrap();
        let open = store.list_open(project).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, id);
        assert_eq!(open[0].project_id, project);
        assert_eq!(open[0].title, "Buy milk");
        assert_eq!(open[0].description, "Two liters\nOrganic");
        assert_eq!(open[0].completed, None);
        // "YYYY-MM-DD HH:MM"
        assert_eq!(open[0].created.len(), 16);
        assert!(open[0].created.starts_with("20"));
    }

    #[test]
    fn update_changes_text_and_keeps_the_place_in_the_list() {
        let (store, project, ids) = store_with(&["a", "b", "c"]);
        store.update(ids[0], "new", "details", project).unwrap();
        let open = store.list_open(project).unwrap();
        assert_eq!(titles(&open), ["new", "b", "c"]);
        assert_eq!(open[0].description, "details");
    }

    #[test]
    fn done_moves_task_to_history_newest_completion_first() {
        let (store, project, ids) = store_with(&["a", "b", "c"]);
        store.set_done(ids[0]).unwrap();
        store.set_done(ids[2]).unwrap();
        assert_eq!(titles(&store.list_open(project).unwrap()), ["b"]);
        let done = store.list_done(project).unwrap();
        assert_eq!(titles(&done), ["c", "a"]);
        assert!(done[0].completed.is_some());
    }

    #[test]
    fn reopen_returns_task_to_the_bottom() {
        let (store, project, ids) = store_with(&["a", "b", "c"]);
        store.set_done(ids[0]).unwrap();
        store.reopen(ids[0]).unwrap();
        assert_eq!(titles(&store.list_open(project).unwrap()), ["b", "c", "a"]);
        assert!(store.list_done(project).unwrap().is_empty());
    }

    #[test]
    fn delete_removes_from_either_list() {
        let (store, project, ids) = store_with(&["a", "b"]);
        store.set_done(ids[1]).unwrap();
        store.delete(ids[0]).unwrap();
        store.delete(ids[1]).unwrap();
        assert!(store.list_open(project).unwrap().is_empty());
        assert!(store.list_done(project).unwrap().is_empty());
    }

    #[test]
    fn save_order_is_kept_and_new_tasks_still_go_to_the_bottom() {
        let (store, project, ids) = store_with(&["a", "b", "c"]);
        // Display order is a, b, c. Move "c" to the top.
        store.save_order(&[ids[2], ids[0], ids[1]]).unwrap();
        assert_eq!(titles(&store.list_open(project).unwrap()), ["c", "a", "b"]);
        store.insert(project, "d", "").unwrap();
        assert_eq!(
            titles(&store.list_open(project).unwrap()),
            ["c", "a", "b", "d"]
        );
    }

    #[test]
    fn a_task_added_during_a_reorder_stays_at_the_bottom() {
        // Positions 5 and 9: there is room for a new task above zero.
        let store = Store::init(version_1_database(&[("a", 5, None), ("b", 9, None)])).unwrap();
        let project = store.current_project().unwrap().unwrap().id;
        let ids: Vec<i64> = store
            .list_open(project)
            .unwrap()
            .iter()
            .map(|t| t.id)
            .collect();
        // Another running termido adds a task before the order is saved.
        store.insert(project, "c", "").unwrap();
        store.save_order(&[ids[1], ids[0]]).unwrap();
        assert_eq!(titles(&store.list_open(project).unwrap()), ["a", "b", "c"]);
    }

    // ---- projects ----

    #[test]
    fn a_new_database_has_no_project() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.list_projects().unwrap().is_empty());
        assert_eq!(store.current_project().unwrap(), None);
        assert!(store.list_latest_open(None).unwrap().is_empty());
    }

    #[test]
    fn projects_are_listed_by_name_with_their_counts() {
        let store = Store::open_in_memory().unwrap();
        let work = store.create_project("work").unwrap();
        let home = store.create_project("Home").unwrap();
        store.create_project("Ärenden").unwrap();
        let a = store.insert(work, "a", "").unwrap();
        store.insert(work, "b", "").unwrap();
        store.insert(home, "c", "").unwrap();
        store.set_done(a).unwrap();

        let projects = store.list_projects().unwrap();
        assert_eq!(names(&projects), ["Home", "work", "Ärenden"]);
        assert_eq!((projects[0].open, projects[0].done), (1, 0));
        assert_eq!((projects[1].open, projects[1].done), (1, 1));
        assert_eq!((projects[2].open, projects[2].done), (0, 0));
    }

    #[test]
    fn each_project_has_its_own_tasks_and_its_own_order() {
        let store = Store::open_in_memory().unwrap();
        let work = store.create_project("Work").unwrap();
        let home = store.create_project("Home").unwrap();
        let w1 = store.insert(work, "w1", "").unwrap();
        let h1 = store.insert(home, "h1", "").unwrap();
        let w2 = store.insert(work, "w2", "").unwrap();
        store.insert(home, "h2", "").unwrap();

        assert_eq!(titles(&store.list_open(work).unwrap()), ["w1", "w2"]);
        assert_eq!(titles(&store.list_open(home).unwrap()), ["h1", "h2"]);

        // Reordering one project leaves the other alone, and new tasks still
        // land at the bottom in both.
        store.save_order(&[w2, w1]).unwrap();
        assert_eq!(titles(&store.list_open(work).unwrap()), ["w2", "w1"]);
        assert_eq!(titles(&store.list_open(home).unwrap()), ["h1", "h2"]);
        store.insert(work, "w3", "").unwrap();
        store.insert(home, "h3", "").unwrap();
        assert_eq!(titles(&store.list_open(work).unwrap()), ["w2", "w1", "w3"]);
        assert_eq!(titles(&store.list_open(home).unwrap()), ["h1", "h2", "h3"]);

        store.set_done(h1).unwrap();
        assert_eq!(titles(&store.list_done(home).unwrap()), ["h1"]);
        assert!(store.list_done(work).unwrap().is_empty());
    }

    #[test]
    fn a_moved_task_lands_at_the_bottom_of_its_new_project() {
        let store = Store::open_in_memory().unwrap();
        let work = store.create_project("Work").unwrap();
        let home = store.create_project("Home").unwrap();
        let old = store.insert(work, "old task", "").unwrap();
        store.insert(home, "h1", "").unwrap();
        store.insert(home, "h2", "").unwrap();

        store.update(old, "old task", "", home).unwrap();
        assert!(store.list_open(work).unwrap().is_empty());
        let open = store.list_open(home).unwrap();
        assert_eq!(titles(&open), ["h1", "h2", "old task"]);
        assert_eq!(open[2].project_id, home);
    }

    #[test]
    fn a_completed_task_can_be_moved_and_stays_completed() {
        let store = Store::open_in_memory().unwrap();
        let work = store.create_project("Work").unwrap();
        let home = store.create_project("Home").unwrap();
        let task = store.insert(work, "t", "").unwrap();
        store.set_done(task).unwrap();
        store.update(task, "t", "", home).unwrap();
        assert!(store.list_done(work).unwrap().is_empty());
        assert_eq!(titles(&store.list_done(home).unwrap()), ["t"]);
        assert!(store.list_open(home).unwrap().is_empty());
    }

    #[test]
    fn project_names_are_trimmed_required_and_limited() {
        let store = Store::open_in_memory().unwrap();
        let id = store.create_project("  My   project \n").unwrap();
        assert_eq!(store.list_projects().unwrap()[0].name, "My project");
        assert!(store.create_project("").is_err());
        assert!(store.create_project("   ").is_err());
        assert!(
            store
                .create_project(&"x".repeat(MAX_PROJECT_NAME + 1))
                .is_err()
        );
        // Counted in characters, not bytes.
        store.create_project(&"ö".repeat(MAX_PROJECT_NAME)).unwrap();
        assert!(store.rename_project(id, " ").is_err());
        assert_eq!(store.list_projects().unwrap().len(), 2);
    }

    #[test]
    fn project_names_are_unique_ignoring_case() {
        let store = Store::open_in_memory().unwrap();
        let work = store.create_project("Work").unwrap();
        let other = store.create_project("Övrigt").unwrap();
        assert!(store.create_project("work").is_err());
        assert!(store.create_project(" WORK ").is_err());
        assert!(store.create_project("övrigt").is_err(), "non-ASCII letters");
        assert!(store.rename_project(other, "WORK").is_err());

        // A project may change the case of its own name.
        store.rename_project(work, "WORK").unwrap();
        store.rename_project(work, "WORK").unwrap();
        assert_eq!(names(&store.list_projects().unwrap()), ["WORK", "Övrigt"]);

        assert_eq!(store.project_by_name("work").unwrap().unwrap().id, work);
        assert_eq!(store.project_by_name("ÖVRIGT").unwrap().unwrap().id, other);
        assert_eq!(store.project_by_name("  work\n").unwrap().unwrap().id, work);
        assert_eq!(store.project_by_name("nope").unwrap(), None);
    }

    #[test]
    fn removing_a_project_removes_its_tasks_only() {
        let store = Store::open_in_memory().unwrap();
        let work = store.create_project("Work").unwrap();
        let home = store.create_project("Home").unwrap();
        let done = store.insert(work, "w done", "").unwrap();
        store.insert(work, "w open", "").unwrap();
        store.insert(home, "h1", "").unwrap();
        store.set_done(done).unwrap();

        store.delete_project(work).unwrap();
        assert_eq!(names(&store.list_projects().unwrap()), ["Home"]);
        assert_eq!(titles(&store.list_open(home).unwrap()), ["h1"]);
        let left: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM tasks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 1, "no task of the removed project is left behind");
    }

    #[test]
    fn the_last_project_cannot_be_removed() {
        let store = Store::open_in_memory().unwrap();
        let only = store.create_project("Only").unwrap();
        assert!(store.delete_project(only).is_err());
        assert_eq!(store.list_projects().unwrap().len(), 1);
    }

    #[test]
    fn current_project_is_the_one_opened_last_not_the_one_created_last() {
        let store = Store::open_in_memory().unwrap();
        let work = store.create_project("Work").unwrap();
        let home = store.create_project("Home").unwrap();
        store.set_current_project(work).unwrap();
        assert_eq!(store.current_project().unwrap().unwrap().id, work);

        // Creating a project does not switch to it.
        store.create_project("Later").unwrap();
        assert_eq!(store.current_project().unwrap().unwrap().id, work);

        store.set_current_project(home).unwrap();
        assert_eq!(store.current_project().unwrap().unwrap().id, home);

        // Removing the current project falls back to the one before it.
        store.delete_project(home).unwrap();
        assert_eq!(store.current_project().unwrap().unwrap().id, work);
    }

    #[test]
    fn latest_open_tasks_span_projects_newest_first() {
        let store = Store::open_in_memory().unwrap();
        let work = store.create_project("Work").unwrap();
        let home = store.create_project("Home").unwrap();
        let w1 = store.insert(work, "w1", "").unwrap();
        store.insert(home, "h1", "").unwrap();
        let w2 = store.insert(work, "w2", "").unwrap();
        let h2 = store.insert(home, "h2", "").unwrap();
        // Neither the manual order nor completed tasks affect "latest".
        store.save_order(&[w1, w2]).unwrap();
        store.set_done(h2).unwrap();

        let listed = |limit| -> Vec<String> {
            store
                .list_latest_open(limit)
                .unwrap()
                .into_iter()
                .map(|(project, task)| format!("{project}/{}", task.title))
                .collect()
        };
        assert_eq!(listed(None), ["Work/w2", "Home/h1", "Work/w1"]);
        assert_eq!(listed(Some(2)), ["Work/w2", "Home/h1"]);
        assert!(listed(Some(0)).is_empty());
    }

    // ---- schema ----

    #[test]
    fn upgrade_puts_existing_tasks_in_the_default_project() {
        // Positions 5, 9, 7: the manual order is b, c, a. "d" is completed.
        let conn = version_1_database(&[
            ("a", 5, None),
            ("b", 9, None),
            ("c", 7, None),
            ("d", 3, Some(2000)),
        ]);
        let store = Store::init(conn).unwrap();

        let projects = store.list_projects().unwrap();
        assert_eq!(names(&projects), [DEFAULT_PROJECT]);
        assert_eq!((projects[0].open, projects[0].done), (3, 1));
        let default = projects[0].id;
        assert_eq!(store.current_project().unwrap().unwrap().id, default);

        let open = store.list_open(default).unwrap();
        assert_eq!(titles(&open), ["b", "c", "a"], "order is kept");
        assert_eq!(open[0].description, "note");
        assert_eq!(titles(&store.list_done(default).unwrap()), ["d"]);

        // The upgraded database behaves like any other.
        store.insert(default, "e", "").unwrap();
        assert_eq!(
            titles(&store.list_open(default).unwrap()),
            ["b", "c", "a", "e"]
        );
    }

    #[test]
    fn upgrade_of_an_empty_database_creates_no_project() {
        let store = Store::init(version_1_database(&[])).unwrap();
        assert!(store.list_projects().unwrap().is_empty());
    }

    #[test]
    fn upgrade_runs_only_once() {
        let dir = std::env::temp_dir().join(format!("termido-upgrade-{}", std::process::id()));
        let path = dir.join("tasks.db");
        fs::create_dir_all(&dir).unwrap();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA_1).unwrap();
            conn.execute(
                "INSERT INTO tasks (title, position, created_at, updated_at) VALUES ('a', 1, 1, 1)",
                [],
            )
            .unwrap();
        }
        for _ in 0..2 {
            let store = Store::open(&path).unwrap();
            let projects = store.list_projects().unwrap();
            assert_eq!(names(&projects), [DEFAULT_PROJECT]);
            assert_eq!(titles(&store.list_open(projects[0].id).unwrap()), ["a"]);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn data_order_and_current_project_survive_reopening_the_file() {
        let dir = std::env::temp_dir().join(format!("termido-test-{}", std::process::id()));
        let path = dir.join("nested").join("tasks.db");
        let (work, home) = {
            let store = Store::open(&path).unwrap();
            let work = store.create_project("Work").unwrap();
            let home = store.create_project("Home").unwrap();
            let a = store.insert(work, "a", "").unwrap();
            let b = store.insert(work, "b", "").unwrap();
            let c = store.insert(work, "c", "").unwrap();
            store.insert(home, "h", "").unwrap();
            store.save_order(&[c, b, a]).unwrap();
            store.set_done(b).unwrap();
            store.set_current_project(home).unwrap();
            store.set_current_project(work).unwrap();
            (work, home)
        };
        let store = Store::open(&path).unwrap();
        assert_eq!(store.current_project().unwrap().unwrap().id, work);
        assert_eq!(titles(&store.list_open(work).unwrap()), ["c", "a"]);
        assert_eq!(titles(&store.list_done(work).unwrap()), ["b"]);
        assert_eq!(titles(&store.list_open(home).unwrap()), ["h"]);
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
