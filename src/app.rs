//! Application state and key handling. Nothing in here draws to the screen.

use std::cell::Cell;

use anyhow::{Result, bail};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::db::{DEFAULT_PROJECT, Project, Store, Task};
use crate::form::{Form, FormOutcome, NameInput};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Open tasks of the current project.
    Main,
    /// Completed tasks of the current project.
    History,
    /// All projects.
    Projects,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormTarget {
    New,
    Edit(i64),
}

/// What a project name popup is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameTarget {
    /// The question at the very first start, before any project exists.
    First,
    New,
    Rename(i64),
}

pub enum Confirm {
    /// Permanently delete a task.
    Remove { id: i64, title: String },
    /// Permanently delete a project and the `tasks` tasks in it.
    RemoveProject { id: i64, name: String, tasks: usize },
    /// Leave a form that has unsaved changes. The form is kept so that
    /// answering "no" brings it back untouched.
    Discard { form: Box<Form>, target: FormTarget },
}

pub enum Mode {
    /// Browsing the list.
    List,
    /// Moving the task under the cursor. `original` is restored on cancel.
    Reorder {
        original: Vec<Task>,
        original_cursor: usize,
    },
    /// Read-only popup for one task.
    Details { id: i64, scroll: u16 },
    /// New / Edit popup.
    Form { form: Box<Form>, target: FormTarget },
    /// Popup with one field for a project name.
    ProjectName {
        input: Box<NameInput>,
        target: NameTarget,
        error: Option<String>,
    },
    /// Popup for switching to another project. `cursor` counts within the
    /// projects that match the filter.
    Picker {
        filter: Box<NameInput>,
        cursor: usize,
    },
    /// A y/n question.
    Confirm(Confirm),
}

pub struct App {
    store: Store,
    pub view: View,
    /// The project whose tasks are shown; `None` until the first one exists.
    project_id: Option<i64>,
    /// All projects, sorted by name.
    pub projects: Vec<Project>,
    pub open: Vec<Task>,
    pub done: Vec<Task>,
    main_cursor: usize,
    history_cursor: usize,
    projects_cursor: usize,
    pub mode: Mode,
    pub should_quit: bool,
    /// Last failed action, shown in the header until the next key press.
    pub error: Option<String>,
    /// How many tasks PageUp / PageDown skip; set from the terminal height.
    pub page: usize,
    // Remembered by the renderer between frames: where each list is scrolled
    // to, and how far the open Details popup can scroll.
    pub main_offset: Cell<usize>,
    pub history_offset: Cell<usize>,
    pub projects_offset: Cell<usize>,
    pub details_max_scroll: Cell<u16>,
}

impl App {
    /// Starts in `project` when one is given, else in the project that was
    /// open last. A database without any project starts by asking for one.
    pub fn new(store: Store, project: Option<i64>) -> Result<Self> {
        let project_id = match project {
            Some(id) => {
                store.set_current_project(id)?;
                Some(id)
            }
            None => store.current_project()?.map(|project| project.id),
        };
        let mode = match project_id {
            Some(_) => Mode::List,
            None => name_popup(NameTarget::First, ""),
        };
        let mut app = Self {
            store,
            view: View::Main,
            project_id,
            projects: Vec::new(),
            open: Vec::new(),
            done: Vec::new(),
            main_cursor: 0,
            history_cursor: 0,
            projects_cursor: 0,
            mode,
            should_quit: false,
            error: None,
            page: 10,
            main_offset: Cell::new(0),
            history_offset: Cell::new(0),
            projects_offset: Cell::new(0),
            details_max_scroll: Cell::new(0),
        };
        app.reload()?;
        Ok(app)
    }

    /// The project whose tasks are shown.
    pub fn project(&self) -> Option<&Project> {
        self.projects
            .iter()
            .find(|project| Some(project.id) == self.project_id)
    }

    /// The projects whose name contains `filter`, ignoring case.
    pub fn matching_projects(&self, filter: &str) -> Vec<&Project> {
        let filter = filter.to_lowercase();
        self.projects
            .iter()
            .filter(|project| project.name.to_lowercase().contains(&filter))
            .collect()
    }

    /// The tasks of the view that is on screen.
    pub fn tasks(&self) -> &[Task] {
        match self.view {
            View::Main => &self.open,
            View::History => &self.done,
            View::Projects => &[],
        }
    }

    /// Number of rows in the list that is on screen.
    fn rows(&self) -> usize {
        match self.view {
            View::Projects => self.projects.len(),
            View::Main | View::History => self.tasks().len(),
        }
    }

    pub fn cursor(&self) -> usize {
        match self.view {
            View::Main => self.main_cursor,
            View::History => self.history_cursor,
            View::Projects => self.projects_cursor,
        }
    }

    pub fn current(&self) -> Option<&Task> {
        self.tasks().get(self.cursor())
    }

    /// The project under the cursor in the Projects view.
    fn selected_project(&self) -> Option<&Project> {
        self.projects.get(self.projects_cursor)
    }

    /// The projects a task can be put in, for the form's Project field.
    fn project_choices(&self) -> Vec<(i64, String)> {
        self.projects
            .iter()
            .map(|project| (project.id, project.name.clone()))
            .collect()
    }

    /// Looks a task up in either list.
    pub fn task(&self, id: i64) -> Option<&Task> {
        self.open.iter().chain(&self.done).find(|t| t.id == id)
    }

    fn set_cursor(&mut self, index: usize) {
        let index = index.min(self.rows().saturating_sub(1));
        match self.view {
            View::Main => self.main_cursor = index,
            View::History => self.history_cursor = index,
            View::Projects => self.projects_cursor = index,
        }
    }

    fn move_cursor(&mut self, delta: isize) {
        self.set_cursor(self.cursor().saturating_add_signed(delta));
    }

    /// Moves the cursor if `key` is a movement key, and says whether it was.
    fn navigate(&mut self, key: KeyEvent) -> bool {
        let page = self.page.max(1) as isize;
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::PageDown => self.move_cursor(page),
            KeyCode::PageUp => self.move_cursor(-page),
            KeyCode::Home | KeyCode::Char('g') => self.set_cursor(0),
            KeyCode::End | KeyCode::Char('G') => self.set_cursor(usize::MAX),
            _ => return false,
        }
        true
    }

    /// Reads the projects and the current project's tasks again, keeping
    /// each cursor on the row it was on. If that row left its list, the
    /// cursor stays at the same position.
    fn reload(&mut self) -> Result<()> {
        let main_id = self.open.get(self.main_cursor).map(|t| t.id);
        let history_id = self.done.get(self.history_cursor).map(|t| t.id);
        let selected_id = self.selected_project().map(|p| p.id);

        self.projects = self.store.list_projects()?;
        // Another running termido may have removed the project shown here.
        if self.project_id.is_some() && self.project().is_none() {
            self.project_id = self.store.current_project()?.map(|project| project.id);
        }
        (self.open, self.done) = match self.project_id {
            Some(id) => (self.store.list_open(id)?, self.store.list_done(id)?),
            None => (Vec::new(), Vec::new()),
        };

        self.main_cursor = locate(&self.open, |t| t.id, main_id, self.main_cursor);
        self.history_cursor = locate(&self.done, |t| t.id, history_id, self.history_cursor);
        self.projects_cursor = locate(&self.projects, |p| p.id, selected_id, self.projects_cursor);
        Ok(())
    }

    /// Makes `id` the current project and shows its tasks from the top.
    fn open_project(&mut self, id: i64) -> Result<()> {
        self.store.set_current_project(id)?;
        if self.project_id != Some(id) {
            self.project_id = Some(id);
            // Emptied so that the cursors do not look for the tasks of the
            // project that was left.
            self.open.clear();
            self.done.clear();
            self.main_cursor = 0;
            self.history_cursor = 0;
            self.main_offset.set(0);
            self.history_offset.set(0);
        }
        self.reload()
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        self.error = None;
        if let Err(error) = self.dispatch(key) {
            self.error = Some(format!("{error:#}"));
        }
    }

    fn dispatch(&mut self, key: KeyEvent) -> Result<()> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let ctrl_c = ctrl && key.code == KeyCode::Char('c');

        // Take the mode out so that handlers can own what is inside it. Every
        // handler returns the mode to continue in; on an error the app falls
        // back to the list, except for forms and name popups, which never
        // lose their content.
        self.mode = match std::mem::replace(&mut self.mode, Mode::List) {
            Mode::Form { form, target } => self.form_key(form, target, key),
            Mode::Confirm(confirm) => self.confirm_key(confirm, key)?,
            Mode::ProjectName {
                input,
                target,
                error,
            } => self.name_key(input, target, error, key),
            Mode::Picker { filter, cursor } => self.picker_key(filter, cursor, key)?,
            _ if ctrl_c => {
                self.should_quit = true;
                Mode::List
            }
            Mode::List if self.view == View::Projects => self.projects_key(key)?,
            Mode::List => self.list_key(key)?,
            Mode::Reorder {
                original,
                original_cursor,
            } => self.reorder_key(original, original_cursor, key)?,
            Mode::Details { id, scroll } => self.details_key(id, scroll, key),
        };
        Ok(())
    }

    fn list_key(&mut self, key: KeyEvent) -> Result<Mode> {
        // Ctrl/Alt combinations are not list commands (Ctrl+C is handled earlier).
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return Ok(Mode::List);
        }
        // The task views only exist once there is a project.
        let Some(project_id) = self.project_id else {
            return Ok(Mode::List);
        };
        if self.navigate(key) {
            return Ok(Mode::List);
        }
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('n') if self.view == View::Main => {
                let form = Form::new("", "", self.project_choices(), project_id);
                return Ok(Mode::Form {
                    form: Box::new(form),
                    target: FormTarget::New,
                });
            }
            KeyCode::Char('d') | KeyCode::Enter => {
                if let Some(task) = self.current() {
                    return Ok(Mode::Details {
                        id: task.id,
                        scroll: 0,
                    });
                }
            }
            KeyCode::Char('x') | KeyCode::Char(' ') => {
                if let Some(id) = self.current().map(|t| t.id) {
                    match self.view {
                        View::Main => self.store.set_done(id)?,
                        View::History => self.store.reopen(id)?,
                        // Has its own key handler and no current task.
                        View::Projects => {}
                    }
                    self.reload()?;
                }
            }
            KeyCode::Char('r') => {
                if let Some(task) = self.current() {
                    return Ok(Mode::Confirm(Confirm::Remove {
                        id: task.id,
                        title: task.title.clone(),
                    }));
                }
            }
            KeyCode::Char('o') if self.view == View::Main && self.open.len() > 1 => {
                return Ok(Mode::Reorder {
                    original: self.open.clone(),
                    original_cursor: self.main_cursor,
                });
            }
            KeyCode::Char('h') if self.view == View::Main => {
                self.reload()?;
                self.view = View::History;
            }
            KeyCode::Char('m') if self.view == View::History => {
                self.reload()?;
                self.view = View::Main;
            }
            KeyCode::Char('p') => {
                self.reload()?;
                let current = self.projects.iter().position(|p| p.id == project_id);
                return Ok(Mode::Picker {
                    filter: Box::new(NameInput::new("", "Type to filter")),
                    cursor: current.unwrap_or(0),
                });
            }
            KeyCode::Char('P') => {
                self.reload()?;
                let current = self.projects.iter().position(|p| p.id == project_id);
                self.projects_cursor = current.unwrap_or(0);
                self.view = View::Projects;
            }
            _ => {}
        }
        Ok(Mode::List)
    }

    /// Keys of the Projects view.
    fn projects_key(&mut self, key: KeyEvent) -> Result<Mode> {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            || self.navigate(key)
        {
            return Ok(Mode::List);
        }
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('n') => return Ok(name_popup(NameTarget::New, "")),
            KeyCode::Char('e') => {
                if let Some(project) = self.selected_project() {
                    return Ok(name_popup(NameTarget::Rename(project.id), &project.name));
                }
            }
            KeyCode::Char('r') => {
                // Read again so that the question states the current count.
                self.reload()?;
                if self.projects.len() < 2 {
                    bail!("The last project cannot be removed");
                }
                if let Some(project) = self.selected_project() {
                    return Ok(Mode::Confirm(Confirm::RemoveProject {
                        id: project.id,
                        name: project.name.clone(),
                        tasks: project.open + project.done,
                    }));
                }
            }
            KeyCode::Enter => {
                if let Some(id) = self.selected_project().map(|p| p.id) {
                    self.open_project(id)?;
                    self.view = View::Main;
                }
            }
            KeyCode::Char('m') => {
                self.reload()?;
                self.view = View::Main;
            }
            _ => {}
        }
        Ok(Mode::List)
    }

    /// Keys of a project name popup. Never fails: an error is shown inside
    /// the popup so that the typed name is not lost.
    fn name_key(
        &mut self,
        mut input: Box<NameInput>,
        target: NameTarget,
        error: Option<String>,
        key: KeyEvent,
    ) -> Mode {
        let ctrl_c =
            key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
        if key.code == KeyCode::Esc || ctrl_c {
            if target != NameTarget::First {
                return Mode::List;
            }
            // There is nothing behind the first question to return to.
            self.should_quit = true;
            return Mode::ProjectName {
                input,
                target,
                error,
            };
        }
        if key.code == KeyCode::Enter {
            return match self.save_name(&input.text(), target) {
                Ok(()) => Mode::List,
                Err(error) => Mode::ProjectName {
                    input,
                    target,
                    error: Some(format!("{error:#}")),
                },
            };
        }
        // Editing the name clears the complaint about it.
        let error = if input.input(key) { None } else { error };
        Mode::ProjectName {
            input,
            target,
            error,
        }
    }

    fn save_name(&mut self, name: &str, target: NameTarget) -> Result<()> {
        match target {
            NameTarget::First => {
                let name = if name.is_empty() {
                    DEFAULT_PROJECT
                } else {
                    name
                };
                // Another running termido may have created it meanwhile.
                let id = match self.store.project_by_name(name)? {
                    Some(project) => project.id,
                    None => self.store.create_project(name)?,
                };
                self.view = View::Main;
                self.open_project(id)?;
            }
            NameTarget::New => {
                let id = self.store.create_project(name)?;
                self.reload()?;
                self.projects_cursor = locate(&self.projects, |p| p.id, Some(id), 0);
            }
            NameTarget::Rename(id) => {
                self.store.rename_project(id, name)?;
                self.reload()?;
            }
        }
        Ok(())
    }

    /// Keys of the "switch project" popup.
    fn picker_key(
        &mut self,
        mut filter: Box<NameInput>,
        cursor: usize,
        key: KeyEvent,
    ) -> Result<Mode> {
        let ctrl_c =
            key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
        let matches = self.matching_projects(&filter.text());
        let last = matches.len().saturating_sub(1);
        let cursor = match key.code {
            KeyCode::Esc => return Ok(Mode::List),
            _ if ctrl_c => return Ok(Mode::List),
            KeyCode::Enter => {
                // With nothing to switch to, the popup stays open.
                if let Some(id) = matches.get(cursor).map(|project| project.id) {
                    self.open_project(id)?;
                    return Ok(Mode::List);
                }
                cursor
            }
            KeyCode::Down => (cursor + 1).min(last),
            KeyCode::Up => cursor.saturating_sub(1),
            // A changed filter is a new list: start at its top.
            _ if filter.input(key) => 0,
            _ => cursor,
        };
        Ok(Mode::Picker { filter, cursor })
    }

    fn reorder_key(
        &mut self,
        original: Vec<Task>,
        original_cursor: usize,
        key: KeyEvent,
    ) -> Result<Mode> {
        let cursor = self.main_cursor;
        let last = self.open.len().saturating_sub(1);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') if cursor > 0 => {
                self.open.swap(cursor, cursor - 1);
                self.main_cursor = cursor - 1;
            }
            KeyCode::Down | KeyCode::Char('j') if cursor < last => {
                self.open.swap(cursor, cursor + 1);
                self.main_cursor = cursor + 1;
            }
            KeyCode::Home | KeyCode::Char('g') => {
                let task = self.open.remove(cursor);
                self.open.insert(0, task);
                self.main_cursor = 0;
            }
            KeyCode::End | KeyCode::Char('G') => {
                let task = self.open.remove(cursor);
                self.open.push(task);
                self.main_cursor = last;
            }
            KeyCode::Enter | KeyCode::Char('o') => {
                let ids: Vec<i64> = self.open.iter().map(|t| t.id).collect();
                if let Err(error) = self.store.save_order(&ids) {
                    self.open = original;
                    self.main_cursor = original_cursor;
                    return Err(error);
                }
                self.reload()?;
                return Ok(Mode::List);
            }
            KeyCode::Esc => {
                self.open = original;
                self.main_cursor = original_cursor;
                return Ok(Mode::List);
            }
            _ => {}
        }
        Ok(Mode::Reorder {
            original,
            original_cursor,
        })
    }

    fn details_key(&mut self, id: i64, scroll: u16, key: KeyEvent) -> Mode {
        let max = self.details_max_scroll.get();
        let scroll = match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('d') | KeyCode::Enter => {
                return Mode::List;
            }
            KeyCode::Char('e') => {
                return match self.task(id) {
                    Some(task) => Mode::Form {
                        form: Box::new(Form::new(
                            &task.title,
                            &task.description,
                            self.project_choices(),
                            task.project_id,
                        )),
                        target: FormTarget::Edit(id),
                    },
                    None => Mode::List,
                };
            }
            KeyCode::Down | KeyCode::Char('j') => scroll.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => scroll.saturating_sub(1),
            KeyCode::PageDown | KeyCode::Char(' ') => scroll.saturating_add(5),
            KeyCode::PageUp => scroll.saturating_sub(5),
            KeyCode::Home | KeyCode::Char('g') => 0,
            KeyCode::End | KeyCode::Char('G') => max,
            _ => scroll,
        };
        Mode::Details {
            id,
            scroll: scroll.min(max),
        }
    }

    /// Never fails: a save error is shown inside the form so nothing typed is lost.
    fn form_key(&mut self, mut form: Box<Form>, target: FormTarget, key: KeyEvent) -> Mode {
        match form.handle_key(key) {
            FormOutcome::Continue => Mode::Form { form, target },
            FormOutcome::Cancel if form.is_dirty() => {
                Mode::Confirm(Confirm::Discard { form, target })
            }
            FormOutcome::Cancel => self.after_form(target),
            FormOutcome::Submit => match self.save_form(&form, target) {
                Ok(()) => self.after_form(target),
                Err(error) => {
                    form.error = Some(format!("Could not save: {error:#}"));
                    Mode::Form { form, target }
                }
            },
        }
    }

    fn save_form(&mut self, form: &Form, target: FormTarget) -> Result<()> {
        let title = form.title_text();
        let description = form.description_text();
        let project_id = form.project_id();
        match target {
            FormTarget::New => {
                let id = self.store.insert(project_id, &title, &description)?;
                self.reload()?;
                self.view = View::Main;
                // A task created in another project is not in this list, and
                // the cursor stays where it was.
                self.main_cursor = locate(&self.open, |t| t.id, Some(id), self.main_cursor);
            }
            FormTarget::Edit(id) => {
                self.store.update(id, &title, &description, project_id)?;
                self.reload()?;
            }
        }
        Ok(())
    }

    /// Where a closed form returns to: the list after New, the Details popup
    /// after Edit. A task that was moved to another project is no longer on
    /// screen, so its edit returns to the list as well.
    fn after_form(&self, target: FormTarget) -> Mode {
        match target {
            FormTarget::Edit(id) if self.task(id).is_some() => Mode::Details { id, scroll: 0 },
            _ => Mode::List,
        }
    }

    fn confirm_key(&mut self, confirm: Confirm, key: KeyEvent) -> Result<Mode> {
        let yes = matches!(key.code, KeyCode::Char('y' | 'Y'));
        let no = matches!(key.code, KeyCode::Char('n' | 'N') | KeyCode::Esc)
            || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL));
        match confirm {
            Confirm::Remove { id, .. } if yes => {
                self.store.delete(id)?;
                self.reload()?;
                Ok(Mode::List)
            }
            Confirm::Remove { .. } if no => Ok(Mode::List),
            Confirm::RemoveProject { id, .. } if yes => {
                self.store.delete_project(id)?;
                if self.project_id == Some(id)
                    && let Some(next) = self.store.current_project()?
                {
                    // The project on screen is gone: continue in the one that
                    // was used most recently before it.
                    self.open_project(next.id)?;
                } else {
                    self.reload()?;
                }
                Ok(Mode::List)
            }
            Confirm::RemoveProject { .. } if no => Ok(Mode::List),
            Confirm::Discard { target, .. } if yes => Ok(self.after_form(target)),
            Confirm::Discard { form, target } if no => Ok(Mode::Form { form, target }),
            // Any other key: keep asking.
            confirm => Ok(Mode::Confirm(confirm)),
        }
    }
}

/// A popup asking for a project name, starting from `name`.
fn name_popup(target: NameTarget, name: &str) -> Mode {
    let placeholder = match target {
        NameTarget::First => DEFAULT_PROJECT,
        NameTarget::New | NameTarget::Rename(_) => "Project name",
    };
    Mode::ProjectName {
        input: Box::new(NameInput::new(name, placeholder)),
        target,
        error: None,
    }
}

/// The row of the item with `id`, or `fallback` when it is not in the list;
/// always a row that exists.
fn locate<T>(items: &[T], id_of: impl Fn(&T) -> i64, id: Option<i64>, fallback: usize) -> usize {
    id.and_then(|id| items.iter().position(|item| id_of(item) == id))
        .unwrap_or(fallback)
        .min(items.len().saturating_sub(1))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    pub fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    pub fn press(app: &mut App, keys: &str) {
        for c in keys.chars() {
            app.handle_key(key(KeyCode::Char(c)));
        }
    }

    /// An app with one project, "Work", whose Main list reads, top to
    /// bottom, exactly `titles`.
    pub fn app_with(titles: &[&str]) -> App {
        let store = Store::open_in_memory().unwrap();
        let project = store.create_project("Work").unwrap();
        store.set_current_project(project).unwrap();
        for title in titles {
            store.insert(project, title, "").unwrap();
        }
        App::new(store, None).unwrap()
    }

    /// An app on a database that has no project yet.
    pub fn fresh_app() -> App {
        App::new(Store::open_in_memory().unwrap(), None).unwrap()
    }

    /// Adds a project whose Main list reads, top to bottom, `titles`. It
    /// does not become the current project.
    pub fn add_project(app: &mut App, name: &str, titles: &[&str]) -> i64 {
        let id = app.store.create_project(name).unwrap();
        for title in titles {
            app.store.insert(id, title, "").unwrap();
        }
        app.reload().unwrap();
        id
    }

    /// Switches project through the picker, by typing a filter.
    pub fn switch_to(app: &mut App, filter: &str) {
        press(app, "p");
        press(app, filter);
        app.handle_key(key(KeyCode::Enter));
    }

    fn titles(tasks: &[Task]) -> Vec<&str> {
        tasks.iter().map(|t| t.title.as_str()).collect()
    }

    fn stored_open(app: &App) -> Vec<String> {
        stored_open_in(app, app.project_id.unwrap())
    }

    fn stored_open_in(app: &App, project: i64) -> Vec<String> {
        let tasks = app.store.list_open(project).unwrap();
        tasks.into_iter().map(|t| t.title).collect()
    }

    fn project_name(app: &App) -> &str {
        app.project().map_or("", |p| p.name.as_str())
    }

    fn project_names(app: &App) -> Vec<&str> {
        app.projects.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn cursor_moves_and_stops_at_the_ends() {
        let mut app = app_with(&["a", "b", "c"]);
        assert_eq!(app.cursor(), 0);
        press(&mut app, "k");
        assert_eq!(app.cursor(), 0);
        press(&mut app, "jj");
        assert_eq!(app.cursor(), 2);
        app.handle_key(key(KeyCode::Down));
        assert_eq!(app.cursor(), 2);
        press(&mut app, "g");
        assert_eq!(app.cursor(), 0);
        press(&mut app, "G");
        assert_eq!(app.cursor(), 2);
        app.page = 2;
        app.handle_key(key(KeyCode::PageUp));
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn new_task_is_saved_at_the_bottom_and_selected() {
        let mut app = app_with(&["a", "b"]);
        press(&mut app, "n");
        assert!(matches!(app.mode, Mode::Form { .. }));
        press(&mut app, "Buy milk");
        app.handle_key(key(KeyCode::Enter));
        press(&mut app, "two liters");
        app.handle_key(key(KeyCode::Enter));
        press(&mut app, "organic");
        app.handle_key(ctrl('s'));

        assert!(matches!(app.mode, Mode::List));
        assert_eq!(titles(&app.open), ["a", "b", "Buy milk"]);
        assert_eq!(app.open[2].description, "two liters\norganic");
        assert_eq!(app.cursor(), 2);
    }

    #[test]
    fn letters_typed_in_a_form_are_text_not_commands() {
        let mut app = app_with(&["a"]);
        press(&mut app, "n");
        press(&mut app, "qrxhond");
        assert!(matches!(app.mode, Mode::Form { .. }));
        assert!(!app.should_quit);
        app.handle_key(ctrl('s'));
        assert_eq!(titles(&app.open), ["a", "qrxhond"]);
    }

    #[test]
    fn empty_title_keeps_the_form_open() {
        let mut app = app_with(&[]);
        press(&mut app, "n");
        app.handle_key(ctrl('s'));
        let Mode::Form { form, .. } = &app.mode else {
            panic!("form should stay open");
        };
        assert!(form.error.is_some());
        assert!(app.open.is_empty());
    }

    #[test]
    fn escape_on_an_untouched_form_closes_it() {
        let mut app = app_with(&["a"]);
        press(&mut app, "n");
        app.handle_key(key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(titles(&app.open), ["a"]);
    }

    #[test]
    fn escape_on_a_changed_form_asks_before_discarding() {
        let mut app = app_with(&["a"]);
        press(&mut app, "n");
        press(&mut app, "draft");
        app.handle_key(key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Confirm(Confirm::Discard { .. })));

        // "n" returns to the form with the text intact.
        press(&mut app, "n");
        let Mode::Form { form, .. } = &app.mode else {
            panic!("form should be back");
        };
        assert_eq!(form.title_text(), "draft");

        // "y" throws it away.
        app.handle_key(key(KeyCode::Esc));
        press(&mut app, "y");
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(titles(&app.open), ["a"]);
    }

    #[test]
    fn done_moves_to_history_and_reopen_brings_it_back_at_the_bottom() {
        let mut app = app_with(&["a", "b", "c"]);
        press(&mut app, "jx");
        assert_eq!(titles(&app.open), ["a", "c"]);
        assert_eq!(titles(&app.done), ["b"]);
        assert_eq!(app.cursor(), 1, "cursor stays on the same row");

        press(&mut app, "h");
        assert_eq!(app.view, View::History);
        press(&mut app, " ");
        assert!(app.done.is_empty());
        press(&mut app, "m");
        assert_eq!(app.view, View::Main);
        assert_eq!(titles(&app.open), ["a", "c", "b"]);
        assert_eq!(app.current().unwrap().title, "c", "cursor follows its task");
    }

    #[test]
    fn done_on_the_last_row_moves_the_cursor_up() {
        let mut app = app_with(&["a", "b"]);
        press(&mut app, "jx");
        assert_eq!(app.cursor(), 0);
        press(&mut app, "x");
        assert!(app.open.is_empty());
        // Nothing left: every command must be a harmless no-op.
        press(&mut app, "xrdo");
        assert!(matches!(app.mode, Mode::List));
    }

    #[test]
    fn remove_asks_first() {
        let mut app = app_with(&["a", "b"]);
        press(&mut app, "r");
        assert!(matches!(app.mode, Mode::Confirm(Confirm::Remove { .. })));
        press(&mut app, "n");
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(titles(&app.open), ["a", "b"]);

        press(&mut app, "r");
        press(&mut app, "z");
        assert!(
            matches!(app.mode, Mode::Confirm(_)),
            "other keys keep asking"
        );
        press(&mut app, "y");
        assert_eq!(titles(&app.open), ["b"]);
        assert_eq!(stored_open(&app), ["b"]);
    }

    #[test]
    fn remove_works_in_history_too() {
        let mut app = app_with(&["a"]);
        press(&mut app, "xhry");
        assert!(app.done.is_empty());
        assert!(app.open.is_empty());
    }

    #[test]
    fn views_switch_with_h_and_m_only_in_the_right_view() {
        let mut app = app_with(&["a"]);
        press(&mut app, "m");
        assert_eq!(app.view, View::Main);
        press(&mut app, "h");
        assert_eq!(app.view, View::History);
        press(&mut app, "h");
        assert_eq!(app.view, View::History);
        // New and Reorder do nothing in History.
        press(&mut app, "n");
        assert!(matches!(app.mode, Mode::List));
        press(&mut app, "o");
        assert!(matches!(app.mode, Mode::List));
        press(&mut app, "m");
        assert_eq!(app.view, View::Main);
    }

    #[test]
    fn reorder_moves_the_task_and_saves_on_enter() {
        let mut app = app_with(&["a", "b", "c"]);
        press(&mut app, "o");
        assert!(matches!(app.mode, Mode::Reorder { .. }));
        press(&mut app, "jj");
        assert_eq!(titles(&app.open), ["b", "c", "a"]);
        assert_eq!(app.cursor(), 2);
        press(&mut app, "j");
        assert_eq!(
            titles(&app.open),
            ["b", "c", "a"],
            "cannot move past the end"
        );
        assert_eq!(stored_open(&app), ["a", "b", "c"], "not saved yet");

        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(stored_open(&app), ["b", "c", "a"]);
        assert_eq!(app.current().unwrap().title, "a");
    }

    #[test]
    fn reorder_escape_restores_the_order() {
        let mut app = app_with(&["a", "b", "c"]);
        press(&mut app, "jo");
        press(&mut app, "k");
        assert_eq!(titles(&app.open), ["b", "a", "c"]);
        app.handle_key(key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(titles(&app.open), ["a", "b", "c"]);
        assert_eq!(app.cursor(), 1);
        assert_eq!(stored_open(&app), ["a", "b", "c"]);
    }

    #[test]
    fn reorder_can_jump_to_top_and_bottom() {
        let mut app = app_with(&["a", "b", "c"]);
        press(&mut app, "joG");
        assert_eq!(titles(&app.open), ["a", "c", "b"]);
        press(&mut app, "g");
        assert_eq!(titles(&app.open), ["b", "a", "c"]);
        press(&mut app, "o");
        assert_eq!(stored_open(&app), ["b", "a", "c"]);
    }

    #[test]
    fn new_task_goes_below_a_custom_order() {
        let mut app = app_with(&["a", "b", "c"]);
        press(&mut app, "oj");
        app.handle_key(key(KeyCode::Enter));
        press(&mut app, "n");
        press(&mut app, "d");
        app.handle_key(ctrl('s'));
        assert_eq!(titles(&app.open), ["b", "a", "c", "d"]);
    }

    #[test]
    fn details_is_read_only_until_e_and_edit_returns_to_details() {
        let mut app = app_with(&["a", "b"]);
        press(&mut app, "d");
        assert!(matches!(app.mode, Mode::Details { .. }));
        // Typing in the read-only popup changes nothing.
        press(&mut app, "zzz");
        assert_eq!(titles(&app.open), ["a", "b"]);

        press(&mut app, "e");
        assert!(matches!(
            app.mode,
            Mode::Form {
                target: FormTarget::Edit(_),
                ..
            }
        ));
        press(&mut app, "!");
        app.handle_key(ctrl('s'));
        assert!(matches!(app.mode, Mode::Details { .. }));
        assert_eq!(titles(&app.open), ["a!", "b"]);
        assert_eq!(stored_open(&app), ["a!", "b"]);

        app.handle_key(key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::List));
    }

    #[test]
    fn cancelling_an_edit_returns_to_details_unchanged() {
        let mut app = app_with(&["a"]);
        app.handle_key(key(KeyCode::Enter));
        press(&mut app, "e");
        press(&mut app, "zz");
        app.handle_key(key(KeyCode::Esc));
        press(&mut app, "y");
        assert!(matches!(app.mode, Mode::Details { .. }));
        assert_eq!(titles(&app.open), ["a"]);
    }

    #[test]
    fn details_scroll_is_clamped_to_what_the_renderer_reports() {
        let mut app = app_with(&["a"]);
        press(&mut app, "d");
        app.details_max_scroll.set(2);
        press(&mut app, "jjjjj");
        assert!(matches!(app.mode, Mode::Details { scroll: 2, .. }));
        press(&mut app, "k");
        assert!(matches!(app.mode, Mode::Details { scroll: 1, .. }));
    }

    #[test]
    fn quit_keys() {
        let mut app = app_with(&["a"]);
        press(&mut app, "q");
        assert!(app.should_quit);

        let mut app = app_with(&["a"]);
        app.handle_key(ctrl('c'));
        assert!(app.should_quit);

        // In a form, Ctrl+C only leaves the form.
        let mut app = app_with(&["a"]);
        press(&mut app, "n");
        app.handle_key(ctrl('c'));
        assert!(!app.should_quit);
        assert!(matches!(app.mode, Mode::List));
    }

    #[test]
    fn control_combinations_are_not_list_commands() {
        let mut app = app_with(&["a"]);
        app.handle_key(ctrl('n'));
        app.handle_key(ctrl('r'));
        app.handle_key(ctrl('x'));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(titles(&app.open), ["a"]);
    }

    // ---- projects ----

    #[test]
    fn first_start_asks_for_a_project_and_empty_means_default() {
        let mut app = fresh_app();
        assert!(matches!(
            app.mode,
            Mode::ProjectName {
                target: NameTarget::First,
                ..
            }
        ));
        assert!(app.project().is_none());

        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(app.view, View::Main);
        assert_eq!(project_name(&app), "Default");

        // The app is fully usable from here.
        press(&mut app, "n");
        press(&mut app, "Buy milk");
        app.handle_key(ctrl('s'));
        assert_eq!(titles(&app.open), ["Buy milk"]);
    }

    #[test]
    fn first_start_uses_the_typed_name() {
        let mut app = fresh_app();
        // Letters that are commands elsewhere are text here.
        press(&mut app, "  My qpn project ");
        assert!(!app.should_quit);
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(project_name(&app), "My qpn project");
        assert_eq!(project_names(&app), ["My qpn project"]);
    }

    #[test]
    fn first_start_can_be_left_without_creating_anything() {
        for leave in [key(KeyCode::Esc), ctrl('c')] {
            let mut app = fresh_app();
            press(&mut app, "Work");
            app.handle_key(leave);
            assert!(app.should_quit);
            assert!(app.store.list_projects().unwrap().is_empty());
        }
    }

    #[test]
    fn later_starts_open_the_project_used_last() {
        let dir = std::env::temp_dir().join(format!("termido-app-{}", std::process::id()));
        let path = dir.join("tasks.db");
        {
            let mut app = App::new(Store::open(&path).unwrap(), None).unwrap();
            press(&mut app, "Work");
            app.handle_key(key(KeyCode::Enter));
            add_project(&mut app, "Home", &["h1"]);
            switch_to(&mut app, "ho");
            assert_eq!(project_name(&app), "Home");
        }

        let app = App::new(Store::open(&path).unwrap(), None).unwrap();
        assert!(matches!(app.mode, Mode::List), "no question this time");
        assert_eq!(project_name(&app), "Home");
        assert_eq!(titles(&app.open), ["h1"]);

        // A project asked for at start wins, and is remembered after that.
        let work = app.store.project_by_name("work").unwrap().unwrap().id;
        drop(app);
        let app = App::new(Store::open(&path).unwrap(), Some(work)).unwrap();
        assert_eq!(project_name(&app), "Work");
        drop(app);
        let app = App::new(Store::open(&path).unwrap(), None).unwrap();
        assert_eq!(project_name(&app), "Work");
        drop(app);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_project_shows_its_own_tasks_and_history() {
        let mut app = app_with(&["w1"]);
        add_project(&mut app, "Home", &["h1", "h2"]);
        assert_eq!(project_name(&app), "Work", "adding does not switch");
        assert_eq!(titles(&app.open), ["w1"]);
        press(&mut app, "x");
        assert_eq!(titles(&app.done), ["w1"]);

        press(&mut app, "p");
        assert!(
            matches!(app.mode, Mode::Picker { cursor: 1, .. }),
            "the picker starts on the current project"
        );
        app.handle_key(key(KeyCode::Up));
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(project_name(&app), "Home");
        assert_eq!(titles(&app.open), ["h1", "h2"]);
        assert!(app.done.is_empty());

        // A new task lands in the project that is open.
        press(&mut app, "n");
        press(&mut app, "h3");
        app.handle_key(ctrl('s'));
        assert_eq!(titles(&app.open), ["h1", "h2", "h3"]);

        switch_to(&mut app, "wo");
        assert!(app.open.is_empty());
        assert_eq!(titles(&app.done), ["w1"]);
    }

    #[test]
    fn switching_project_starts_at_the_top_of_its_list() {
        let mut app = app_with(&["a", "b", "c"]);
        add_project(&mut app, "Home", &["h1", "h2", "h3"]);
        press(&mut app, "jj");
        app.main_offset.set(2);
        switch_to(&mut app, "home");
        assert_eq!(app.cursor(), 0);
        assert_eq!(app.main_offset.get(), 0);
    }

    #[test]
    fn picker_filters_as_you_type_ignoring_case() {
        let mut app = app_with(&[]);
        add_project(&mut app, "Home", &[]);
        add_project(&mut app, "Workshop", &[]);
        press(&mut app, "p");
        press(&mut app, "WOR");
        let Mode::Picker { filter, cursor } = &app.mode else {
            panic!("the picker should be open");
        };
        assert_eq!(*cursor, 0, "a new filter starts at the top");
        let matches = app.matching_projects(&filter.text());
        let names: Vec<&str> = matches.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Work", "Workshop"]);

        for _ in 0..3 {
            app.handle_key(key(KeyCode::Down));
        }
        assert!(
            matches!(app.mode, Mode::Picker { cursor: 1, .. }),
            "the cursor stops at the last match"
        );
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(project_name(&app), "Workshop");
    }

    #[test]
    fn picker_can_be_left_without_switching() {
        let mut app = app_with(&["a"]);
        add_project(&mut app, "Home", &[]);

        // Nothing matches: Enter does nothing.
        press(&mut app, "p");
        press(&mut app, "zq");
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Picker { .. }));
        assert!(!app.should_quit, "q is text in the filter");
        app.handle_key(key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(project_name(&app), "Work");
        assert_eq!(titles(&app.open), ["a"]);

        // Ctrl+C only closes the popup.
        press(&mut app, "p");
        app.handle_key(key(KeyCode::Up));
        app.handle_key(ctrl('c'));
        assert!(matches!(app.mode, Mode::List));
        assert!(!app.should_quit);
        assert_eq!(project_name(&app), "Work");
    }

    #[test]
    fn picker_keeps_the_view_it_was_opened_from() {
        let mut app = app_with(&["a"]);
        add_project(&mut app, "Home", &["h1"]);
        press(&mut app, "h");
        switch_to(&mut app, "home");
        assert_eq!(app.view, View::History);
        assert_eq!(project_name(&app), "Home");
    }

    #[test]
    fn projects_view_creates_and_opens_projects() {
        let mut app = app_with(&["a"]);
        press(&mut app, "P");
        assert_eq!(app.view, View::Projects);

        press(&mut app, "n");
        assert!(matches!(
            app.mode,
            Mode::ProjectName {
                target: NameTarget::New,
                ..
            }
        ));
        press(&mut app, "Home");
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(project_names(&app), ["Home", "Work"]);
        assert_eq!(app.cursor(), 0, "the cursor is on the new project");
        assert_eq!(project_name(&app), "Work", "creating does not switch");

        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.view, View::Main);
        assert_eq!(project_name(&app), "Home");
        assert!(app.open.is_empty());

        // Back in the Projects view the cursor starts on the current
        // project, and leaving with m does not switch.
        press(&mut app, "P");
        assert_eq!(app.cursor(), 0);
        press(&mut app, "jm");
        assert_eq!(app.view, View::Main);
        assert_eq!(project_name(&app), "Home");
    }

    #[test]
    fn projects_view_can_be_reached_from_history() {
        let mut app = app_with(&["a"]);
        press(&mut app, "hP");
        assert_eq!(app.view, View::Projects);
        press(&mut app, "m");
        assert_eq!(app.view, View::Main);
    }

    #[test]
    fn a_project_name_must_be_new_and_not_empty() {
        let mut app = app_with(&[]);
        add_project(&mut app, "Home", &[]);
        press(&mut app, "Pn");
        app.handle_key(key(KeyCode::Enter));
        assert!(
            matches!(&app.mode, Mode::ProjectName { error: Some(_), .. }),
            "an empty name is refused"
        );

        press(&mut app, "home");
        app.handle_key(key(KeyCode::Enter));
        let Mode::ProjectName { input, error, .. } = &app.mode else {
            panic!("the popup should stay open");
        };
        assert_eq!(input.text(), "home", "the typed name is kept");
        assert!(error.as_deref().unwrap().contains("Home"), "{error:?}");

        press(&mut app, "2");
        assert!(
            matches!(&app.mode, Mode::ProjectName { error: None, .. }),
            "typing clears the error"
        );
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(project_names(&app), ["Home", "home2", "Work"]);

        // Esc leaves the popup without creating anything.
        press(&mut app, "n");
        press(&mut app, "x");
        app.handle_key(key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(project_names(&app).len(), 3);
        assert!(!app.should_quit);
    }

    #[test]
    fn rename_keeps_the_project_current_and_under_the_cursor() {
        let mut app = app_with(&["a"]);
        add_project(&mut app, "Home", &[]);
        press(&mut app, "P");
        assert_eq!(app.cursor(), 1);
        press(&mut app, "e");
        let Mode::ProjectName { input, target, .. } = &app.mode else {
            panic!("the rename popup should be open");
        };
        assert!(matches!(target, NameTarget::Rename(_)));
        assert_eq!(input.text(), "Work", "starts from the current name");

        for _ in 0..4 {
            app.handle_key(key(KeyCode::Backspace));
        }
        press(&mut app, "Atelier");
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(project_names(&app), ["Atelier", "Home"]);
        assert_eq!(app.cursor(), 0, "the cursor follows the project");
        assert_eq!(project_name(&app), "Atelier");
        assert_eq!(titles(&app.open), ["a"]);

        // Taking another project's name is refused.
        press(&mut app, "e");
        press(&mut app, "x");
        for _ in 0..8 {
            app.handle_key(key(KeyCode::Backspace));
        }
        press(&mut app, "HOME");
        app.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            &app.mode,
            Mode::ProjectName { error: Some(_), .. }
        ));
        app.handle_key(key(KeyCode::Esc));
        assert_eq!(project_names(&app), ["Atelier", "Home"]);
    }

    #[test]
    fn removing_a_project_asks_first_and_states_its_tasks() {
        let mut app = app_with(&["a"]);
        let home = add_project(&mut app, "Home", &["h1", "h2", "h3"]);
        let first = app.store.list_open(home).unwrap()[0].id;
        app.store.set_done(first).unwrap();

        press(&mut app, "Pkr");
        let Mode::Confirm(Confirm::RemoveProject { name, tasks, .. }) = &app.mode else {
            panic!("should ask before removing");
        };
        assert_eq!(name, "Home");
        assert_eq!(*tasks, 3, "open and completed tasks are counted");

        press(&mut app, "n");
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(project_names(&app), ["Home", "Work"]);

        press(&mut app, "ry");
        assert_eq!(project_names(&app), ["Work"]);
        assert_eq!(app.view, View::Projects);
        assert!(app.store.list_open(home).unwrap().is_empty());
        assert!(app.store.list_done(home).unwrap().is_empty());
        assert_eq!(project_name(&app), "Work");
        press(&mut app, "m");
        assert_eq!(titles(&app.open), ["a"], "other projects are untouched");
    }

    #[test]
    fn the_last_project_cannot_be_removed() {
        let mut app = app_with(&["a"]);
        press(&mut app, "Pr");
        assert!(matches!(app.mode, Mode::List));
        assert!(app.error.as_deref().unwrap().contains("last project"));
        assert_eq!(project_names(&app), ["Work"]);
        press(&mut app, "j");
        assert!(app.error.is_none(), "the message goes away on the next key");
    }

    #[test]
    fn removing_the_current_project_continues_in_the_one_used_before() {
        let mut app = app_with(&["a"]);
        add_project(&mut app, "Home", &["h1"]);
        add_project(&mut app, "Play", &["p1"]);
        switch_to(&mut app, "home");
        switch_to(&mut app, "play");
        assert_eq!(project_name(&app), "Play");

        press(&mut app, "P");
        assert_eq!(app.cursor(), 1, "on the current project");
        press(&mut app, "ry");
        assert_eq!(project_names(&app), ["Home", "Work"]);
        assert_eq!(project_name(&app), "Home");
        assert_eq!(app.view, View::Projects);
        press(&mut app, "m");
        assert_eq!(titles(&app.open), ["h1"]);
    }

    #[test]
    fn task_commands_do_nothing_in_the_projects_view() {
        let mut app = app_with(&["a"]);
        press(&mut app, "P");
        press(&mut app, "xdohpP ");
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(app.view, View::Projects);
        press(&mut app, "m");
        assert_eq!(titles(&app.open), ["a"]);
        assert!(app.done.is_empty());
    }

    #[test]
    fn editing_a_task_can_move_it_to_another_project() {
        let mut app = app_with(&["a", "b"]);
        let home = add_project(&mut app, "Home", &["h1"]);
        press(&mut app, "jde");
        // Shift+Tab from the title reaches the Project field.
        app.handle_key(key(KeyCode::BackTab));
        app.handle_key(key(KeyCode::Right));
        app.handle_key(ctrl('s'));

        assert!(
            matches!(app.mode, Mode::List),
            "the task is no longer in the project on screen"
        );
        assert_eq!(titles(&app.open), ["a"]);
        assert_eq!(
            stored_open_in(&app, home),
            ["h1", "b"],
            "at the bottom of Home"
        );
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn a_completed_task_can_be_moved_too() {
        let mut app = app_with(&["a"]);
        let home = add_project(&mut app, "Home", &[]);
        press(&mut app, "xhde");
        app.handle_key(key(KeyCode::BackTab));
        app.handle_key(key(KeyCode::Left));
        app.handle_key(ctrl('s'));
        assert!(matches!(app.mode, Mode::List));
        assert!(app.done.is_empty());
        let moved = app.store.list_done(home).unwrap();
        assert_eq!(titles(&moved), ["a"], "still completed");
    }

    #[test]
    fn a_new_task_can_be_created_in_another_project() {
        let mut app = app_with(&["a", "b"]);
        let home = add_project(&mut app, "Home", &[]);
        press(&mut app, "jn");
        press(&mut app, "For home");
        app.handle_key(key(KeyCode::BackTab));
        app.handle_key(key(KeyCode::Left));
        app.handle_key(ctrl('s'));
        assert!(matches!(app.mode, Mode::List));
        assert_eq!(titles(&app.open), ["a", "b"]);
        assert_eq!(app.cursor(), 1, "the cursor stays where it was");
        assert_eq!(stored_open_in(&app, home), ["For home"]);
    }

    #[test]
    fn choosing_another_project_counts_as_an_unsaved_change() {
        let mut app = app_with(&["a"]);
        let home = add_project(&mut app, "Home", &[]);
        press(&mut app, "de");
        app.handle_key(key(KeyCode::BackTab));
        app.handle_key(key(KeyCode::Right));
        app.handle_key(key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Confirm(Confirm::Discard { .. })));
        press(&mut app, "y");
        assert!(matches!(app.mode, Mode::Details { .. }));
        assert_eq!(titles(&app.open), ["a"]);
        assert!(stored_open_in(&app, home).is_empty());
    }

    #[test]
    fn a_project_removed_by_another_instance_does_not_strand_the_app() {
        let mut app = app_with(&["a"]);
        let home = add_project(&mut app, "Home", &["h1"]);
        switch_to(&mut app, "home");
        app.store.delete_project(home).unwrap();

        press(&mut app, "h");
        assert!(app.error.is_none());
        assert_eq!(project_name(&app), "Work");
        press(&mut app, "m");
        assert_eq!(titles(&app.open), ["a"]);
    }
}
