//! Application state and key handling. Nothing in here draws to the screen.

use std::cell::Cell;

use anyhow::Result;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::db::{Store, Task};
use crate::form::{Form, FormOutcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Open tasks.
    Main,
    /// Completed tasks.
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormTarget {
    New,
    Edit(i64),
}

pub enum Confirm {
    /// Permanently delete a task.
    Remove { id: i64, title: String },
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
    /// A y/n question.
    Confirm(Confirm),
}

pub struct App {
    store: Store,
    pub view: View,
    pub open: Vec<Task>,
    pub done: Vec<Task>,
    main_cursor: usize,
    history_cursor: usize,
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
    pub details_max_scroll: Cell<u16>,
}

impl App {
    pub fn new(store: Store) -> Result<Self> {
        let open = store.list_open()?;
        let done = store.list_done()?;
        Ok(Self {
            store,
            view: View::Main,
            open,
            done,
            main_cursor: 0,
            history_cursor: 0,
            mode: Mode::List,
            should_quit: false,
            error: None,
            page: 10,
            main_offset: Cell::new(0),
            history_offset: Cell::new(0),
            details_max_scroll: Cell::new(0),
        })
    }

    /// The tasks of the view that is on screen.
    pub fn tasks(&self) -> &[Task] {
        match self.view {
            View::Main => &self.open,
            View::History => &self.done,
        }
    }

    pub fn cursor(&self) -> usize {
        match self.view {
            View::Main => self.main_cursor,
            View::History => self.history_cursor,
        }
    }

    pub fn current(&self) -> Option<&Task> {
        self.tasks().get(self.cursor())
    }

    /// Looks a task up in either list.
    pub fn task(&self, id: i64) -> Option<&Task> {
        self.open.iter().chain(&self.done).find(|t| t.id == id)
    }

    fn set_cursor(&mut self, index: usize) {
        let index = index.min(self.tasks().len().saturating_sub(1));
        match self.view {
            View::Main => self.main_cursor = index,
            View::History => self.history_cursor = index,
        }
    }

    fn move_cursor(&mut self, delta: isize) {
        self.set_cursor(self.cursor().saturating_add_signed(delta));
    }

    /// Reads both lists again, keeping each cursor on the task it was on.
    /// If that task left the list, the cursor stays at the same row.
    fn reload(&mut self) -> Result<()> {
        let main_id = self.open.get(self.main_cursor).map(|t| t.id);
        let history_id = self.done.get(self.history_cursor).map(|t| t.id);
        self.open = self.store.list_open()?;
        self.done = self.store.list_done()?;
        self.main_cursor = locate(&self.open, main_id, self.main_cursor);
        self.history_cursor = locate(&self.done, history_id, self.history_cursor);
        Ok(())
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
        // back to the list, except for forms, which never lose their content.
        self.mode = match std::mem::replace(&mut self.mode, Mode::List) {
            Mode::Form { form, target } => self.form_key(form, target, key),
            Mode::Confirm(confirm) => self.confirm_key(confirm, key)?,
            _ if ctrl_c => {
                self.should_quit = true;
                Mode::List
            }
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
        let last = self.tasks().len().saturating_sub(1);
        let page = self.page.max(1) as isize;
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::PageDown => self.move_cursor(page),
            KeyCode::PageUp => self.move_cursor(-page),
            KeyCode::Home | KeyCode::Char('g') => self.set_cursor(0),
            KeyCode::End | KeyCode::Char('G') => self.set_cursor(last),
            KeyCode::Char('n') if self.view == View::Main => {
                return Ok(Mode::Form {
                    form: Box::new(Form::new("", "")),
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
            _ => {}
        }
        Ok(Mode::List)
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
                        form: Box::new(Form::new(&task.title, &task.description)),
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
            FormOutcome::Cancel => after_form(target),
            FormOutcome::Submit => match self.save_form(&form, target) {
                Ok(()) => after_form(target),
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
        match target {
            FormTarget::New => {
                let id = self.store.insert(&title, &description)?;
                self.reload()?;
                self.view = View::Main;
                self.main_cursor = locate(&self.open, Some(id), 0);
            }
            FormTarget::Edit(id) => {
                self.store.update(id, &title, &description)?;
                self.reload()?;
            }
        }
        Ok(())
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
            Confirm::Discard { target, .. } if yes => Ok(after_form(target)),
            Confirm::Discard { form, target } if no => Ok(Mode::Form { form, target }),
            // Any other key: keep asking.
            confirm => Ok(Mode::Confirm(confirm)),
        }
    }
}

/// Where a closed form returns to: the list after New, the Details popup after Edit.
fn after_form(target: FormTarget) -> Mode {
    match target {
        FormTarget::New => Mode::List,
        FormTarget::Edit(id) => Mode::Details { id, scroll: 0 },
    }
}

fn locate(tasks: &[Task], id: Option<i64>, fallback: usize) -> usize {
    id.and_then(|id| tasks.iter().position(|t| t.id == id))
        .unwrap_or(fallback)
        .min(tasks.len().saturating_sub(1))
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

    /// An app whose Main list reads, top to bottom, exactly `titles`.
    pub fn app_with(titles: &[&str]) -> App {
        let store = Store::open_in_memory().unwrap();
        for title in titles.iter().rev() {
            store.insert(title, "").unwrap();
        }
        App::new(store).unwrap()
    }

    fn titles(tasks: &[Task]) -> Vec<&str> {
        tasks.iter().map(|t| t.title.as_str()).collect()
    }

    fn stored_open(app: &App) -> Vec<String> {
        let tasks = app.store.list_open().unwrap();
        tasks.into_iter().map(|t| t.title).collect()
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
    fn new_task_is_saved_on_top_and_selected() {
        let mut app = app_with(&["a", "b"]);
        press(&mut app, "jn");
        assert!(matches!(app.mode, Mode::Form { .. }));
        press(&mut app, "Buy milk");
        app.handle_key(key(KeyCode::Enter));
        press(&mut app, "two liters");
        app.handle_key(key(KeyCode::Enter));
        press(&mut app, "organic");
        app.handle_key(ctrl('s'));

        assert!(matches!(app.mode, Mode::List));
        assert_eq!(titles(&app.open), ["Buy milk", "a", "b"]);
        assert_eq!(app.open[0].description, "two liters\norganic");
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn letters_typed_in_a_form_are_text_not_commands() {
        let mut app = app_with(&["a"]);
        press(&mut app, "n");
        press(&mut app, "qrxhond");
        assert!(matches!(app.mode, Mode::Form { .. }));
        assert!(!app.should_quit);
        app.handle_key(ctrl('s'));
        assert_eq!(titles(&app.open), ["qrxhond", "a"]);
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
    fn done_moves_to_history_and_reopen_brings_it_back_on_top() {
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
        assert_eq!(titles(&app.open), ["b", "a", "c"]);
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
    fn new_task_goes_above_a_custom_order() {
        let mut app = app_with(&["a", "b", "c"]);
        press(&mut app, "oj");
        app.handle_key(key(KeyCode::Enter));
        press(&mut app, "n");
        press(&mut app, "d");
        app.handle_key(ctrl('s'));
        assert_eq!(titles(&app.open), ["d", "b", "a", "c"]);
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
}
