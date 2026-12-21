//! Text input for the popups: the task editor (title, description, project)
//! and the one-line field used for project names and the project filter.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Modifier, Style};
use ratatui_textarea::{CursorMove, TextArea, WrapMode};

use crate::db::MAX_PROJECT_NAME;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Description,
    Project,
}

/// What the caller should do after the form has seen a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormOutcome {
    /// Keep the form open.
    Continue,
    /// The user asked to save and the content is valid.
    Submit,
    /// The user asked to leave without saving.
    Cancel,
}

/// The editor behind the New and Edit popups.
pub struct Form {
    pub title: TextArea<'static>,
    pub description: TextArea<'static>,
    pub focus: Field,
    /// Validation or save error shown inside the popup.
    pub error: Option<String>,
    /// The projects the task can be put in, as (id, name).
    projects: Vec<(i64, String)>,
    /// Index into `projects` of the chosen one.
    project: usize,
    initial_title: String,
    initial_description: String,
    initial_project_id: i64,
}

impl Form {
    /// `projects` lists the projects to choose from as (id, name);
    /// `project_id` is the one the task is in, or will be created in.
    pub fn new(
        title: &str,
        description: &str,
        projects: Vec<(i64, String)>,
        project_id: i64,
    ) -> Self {
        // The title is a single line: fold any stray line breaks into spaces.
        let title_line = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut title_area = TextArea::new(vec![title_line]);
        title_area.set_cursor_line_style(Style::default());
        title_area.set_placeholder_text("What needs doing?");
        title_area.move_cursor(CursorMove::End);

        let mut description_area = TextArea::new(description.lines().map(String::from).collect());
        description_area.set_cursor_line_style(Style::default());
        description_area.set_wrap_mode(WrapMode::WordOrGlyph);
        description_area.set_placeholder_text("Optional. Enter starts a new line.");
        description_area.move_cursor(CursorMove::Bottom);
        description_area.move_cursor(CursorMove::End);

        let project = projects
            .iter()
            .position(|(id, _)| *id == project_id)
            .unwrap_or(0);
        let mut form = Self {
            title: title_area,
            description: description_area,
            focus: Field::Title,
            error: None,
            projects,
            project,
            initial_title: String::new(),
            initial_description: String::new(),
            initial_project_id: project_id,
        };
        form.initial_title = form.title_text();
        form.initial_description = form.description_text();
        form.set_focus(Field::Title);
        form
    }

    /// The title as it will be saved.
    pub fn title_text(&self) -> String {
        self.title.lines().join(" ").trim().to_string()
    }

    /// The description as it will be saved (line breaks kept).
    pub fn description_text(&self) -> String {
        self.description.lines().join("\n").trim_end().to_string()
    }

    /// The project the task will be saved in.
    pub fn project_id(&self) -> i64 {
        self.projects
            .get(self.project)
            .map_or(self.initial_project_id, |(id, _)| *id)
    }

    /// The name of the chosen project.
    pub fn project_name(&self) -> &str {
        self.projects
            .get(self.project)
            .map_or("", |(_, name)| name.as_str())
    }

    /// True when there is another project to move the task to.
    pub fn has_project_choice(&self) -> bool {
        self.projects.len() > 1
    }

    /// True when saving would change something.
    pub fn is_dirty(&self) -> bool {
        self.title_text() != self.initial_title
            || self.description_text() != self.initial_description
            || self.project_id() != self.initial_project_id
    }

    fn set_focus(&mut self, focus: Field) {
        self.focus = focus;
        // Each text area draws its own cursor; show it only in the focused one.
        let visible = Style::default().add_modifier(Modifier::REVERSED);
        let hidden = Style::default();
        let (title, description) = match focus {
            Field::Title => (visible, hidden),
            Field::Description => (hidden, visible),
            Field::Project => (hidden, hidden),
        };
        self.title.set_cursor_style(title);
        self.description.set_cursor_style(description);
    }

    /// The field that Tab (`forward`) or Shift+Tab leads to. The project is
    /// only a stop when there is something to choose.
    fn neighbour(&self, forward: bool) -> Field {
        let fields: &[Field] = if self.has_project_choice() {
            &[Field::Title, Field::Description, Field::Project]
        } else {
            &[Field::Title, Field::Description]
        };
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let step = if forward { 1 } else { fields.len() - 1 };
        fields[(at + step) % fields.len()]
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> FormOutcome {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return FormOutcome::Cancel,
            KeyCode::Char('c') if ctrl => return FormOutcome::Cancel,
            KeyCode::Char('s') if ctrl => {
                if self.title_text().is_empty() {
                    self.error = Some("Title is required".to_string());
                    self.set_focus(Field::Title);
                    return FormOutcome::Continue;
                }
                return FormOutcome::Submit;
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.set_focus(self.neighbour(key.code == KeyCode::Tab));
                return FormOutcome::Continue;
            }
            _ => {}
        }

        match self.focus {
            Field::Title => match key.code {
                KeyCode::Enter => self.set_focus(Field::Description),
                // The text area treats these as "new line"; the title has one line.
                KeyCode::Char('m') if ctrl => {}
                KeyCode::Char('\n' | '\r') => {}
                _ => {
                    if self.title.input(key) {
                        self.error = None;
                    }
                }
            },
            Field::Description => {
                self.description.input(key);
            }
            Field::Project => {
                let count = self.projects.len().max(1);
                match key.code {
                    KeyCode::Right | KeyCode::Down => self.project = (self.project + 1) % count,
                    KeyCode::Left | KeyCode::Up => {
                        self.project = (self.project + count - 1) % count;
                    }
                    _ => {}
                }
            }
        }
        FormOutcome::Continue
    }
}

/// A one-line text field: a project name, or the filter of the project picker.
pub struct NameInput {
    pub area: TextArea<'static>,
}

impl NameInput {
    pub fn new(text: &str, placeholder: &str) -> Self {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut area = TextArea::new(vec![line]);
        area.set_cursor_line_style(Style::default());
        area.set_placeholder_text(placeholder);
        area.move_cursor(CursorMove::End);
        Self { area }
    }

    /// The text without spaces around it.
    pub fn text(&self) -> String {
        self.area.lines().join(" ").trim().to_string()
    }

    /// Gives a key to the field and reports whether the text changed.
    pub fn input(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let full = self.area.lines()[0].chars().count() >= MAX_PROJECT_NAME;
        match key.code {
            // Keys the text area would turn into a line break or a tab.
            KeyCode::Enter | KeyCode::Tab | KeyCode::BackTab => false,
            KeyCode::Char('m') if ctrl => false,
            KeyCode::Char('\n' | '\r') => false,
            // Typing stops at the longest name a project can have.
            KeyCode::Char(_) if full && !ctrl && !alt => false,
            _ => self.area.input(key),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn type_text(form: &mut Form, text: &str) {
        for c in text.chars() {
            form.handle_key(key(KeyCode::Char(c)));
        }
    }

    /// A form for a task in the only project there is.
    fn form(title: &str, description: &str) -> Form {
        Form::new(title, description, vec![(1, "Work".to_string())], 1)
    }

    /// A form for a task in "Work", with two more projects to choose from.
    fn form_with_projects() -> Form {
        let projects = vec![
            (5, "Home".to_string()),
            (9, "Play".to_string()),
            (7, "Work".to_string()),
        ];
        Form::new("Buy milk", "", projects, 7)
    }

    #[test]
    fn typing_fills_title_then_enter_moves_to_description() {
        let mut form = form("", "");
        type_text(&mut form, "Buy milk");
        assert_eq!(form.focus, Field::Title);
        form.handle_key(key(KeyCode::Enter));
        assert_eq!(form.focus, Field::Description);
        assert_eq!(form.title_text(), "Buy milk");
    }

    #[test]
    fn description_keeps_line_breaks() {
        let mut form = form("", "");
        form.handle_key(key(KeyCode::Tab));
        type_text(&mut form, "line one");
        form.handle_key(key(KeyCode::Enter));
        type_text(&mut form, "line two");
        assert_eq!(form.description_text(), "line one\nline two");
        assert_eq!(form.title_text(), "");
    }

    #[test]
    fn title_never_gets_a_line_break() {
        let mut form = form("", "");
        type_text(&mut form, "a");
        form.handle_key(ctrl('m'));
        form.handle_key(key(KeyCode::Char('\n')));
        type_text(&mut form, "b");
        assert_eq!(form.title.lines().len(), 1);
        assert_eq!(form.title_text(), "ab");
    }

    #[test]
    fn tab_and_shift_tab_switch_fields() {
        let mut form = form("", "");
        form.handle_key(key(KeyCode::Tab));
        assert_eq!(form.focus, Field::Description);
        form.handle_key(key(KeyCode::BackTab));
        assert_eq!(form.focus, Field::Title);
        // Tab must not insert anything.
        assert!(!form.is_dirty());
    }

    #[test]
    fn with_one_project_tab_skips_the_project_field() {
        let mut form = form("", "");
        assert!(!form.has_project_choice());
        form.handle_key(key(KeyCode::Tab));
        form.handle_key(key(KeyCode::Tab));
        assert_eq!(form.focus, Field::Title);
        form.handle_key(key(KeyCode::BackTab));
        assert_eq!(form.focus, Field::Description);
        assert_eq!(form.project_id(), 1);
        assert_eq!(form.project_name(), "Work");
    }

    #[test]
    fn tab_reaches_the_project_field_when_there_is_a_choice() {
        let mut form = form_with_projects();
        assert!(form.has_project_choice());
        form.handle_key(key(KeyCode::Tab));
        form.handle_key(key(KeyCode::Tab));
        assert_eq!(form.focus, Field::Project);
        form.handle_key(key(KeyCode::Tab));
        assert_eq!(form.focus, Field::Title);
        form.handle_key(key(KeyCode::BackTab));
        assert_eq!(form.focus, Field::Project);
        form.handle_key(key(KeyCode::BackTab));
        assert_eq!(form.focus, Field::Description);
    }

    #[test]
    fn arrows_choose_the_project_and_wrap_around() {
        let mut form = form_with_projects();
        assert_eq!((form.project_id(), form.project_name()), (7, "Work"));
        form.handle_key(key(KeyCode::BackTab));
        assert_eq!(form.focus, Field::Project);

        form.handle_key(key(KeyCode::Right));
        assert_eq!((form.project_id(), form.project_name()), (5, "Home"));
        assert!(form.is_dirty());
        form.handle_key(key(KeyCode::Right));
        assert_eq!(form.project_name(), "Play");
        form.handle_key(key(KeyCode::Left));
        form.handle_key(key(KeyCode::Left));
        assert_eq!(form.project_name(), "Work");
        assert!(!form.is_dirty(), "back on the project it started in");

        // Text typed while the project is focused goes nowhere.
        type_text(&mut form, "zzz");
        assert_eq!(form.title_text(), "Buy milk");
        assert_eq!(form.description_text(), "");
        assert_eq!(form.handle_key(ctrl('s')), FormOutcome::Submit);
    }

    #[test]
    fn arrows_only_change_the_project_while_it_is_focused() {
        let mut form = form_with_projects();
        form.handle_key(key(KeyCode::Right));
        form.handle_key(key(KeyCode::Left));
        form.handle_key(key(KeyCode::Tab));
        form.handle_key(key(KeyCode::Right));
        assert_eq!(form.project_name(), "Work");
        assert!(!form.is_dirty());
    }

    #[test]
    fn save_requires_a_title() {
        let mut form = form("", "");
        form.handle_key(key(KeyCode::Tab));
        type_text(&mut form, "only a description");
        assert_eq!(form.handle_key(ctrl('s')), FormOutcome::Continue);
        assert!(form.error.is_some());
        assert_eq!(form.focus, Field::Title);

        type_text(&mut form, "T");
        assert!(form.error.is_none(), "typing clears the error");
        assert_eq!(form.handle_key(ctrl('s')), FormOutcome::Submit);
    }

    #[test]
    fn whitespace_only_title_is_rejected() {
        let mut form = form("", "");
        type_text(&mut form, "   ");
        assert_eq!(form.handle_key(ctrl('s')), FormOutcome::Continue);
    }

    #[test]
    fn escape_cancels() {
        let mut form = form("", "");
        assert_eq!(form.handle_key(key(KeyCode::Esc)), FormOutcome::Cancel);
    }

    #[test]
    fn dirty_tracks_real_changes_only() {
        let mut form = form("Buy milk", "Two liters\nOrganic");
        assert!(!form.is_dirty());
        assert_eq!(form.description_text(), "Two liters\nOrganic");
        type_text(&mut form, "!");
        assert!(form.is_dirty());
        form.handle_key(key(KeyCode::Backspace));
        assert!(!form.is_dirty());
    }

    #[test]
    fn editing_starts_with_the_cursor_at_the_end() {
        let mut form = form("Buy", "one\ntwo");
        type_text(&mut form, " milk");
        form.handle_key(key(KeyCode::Tab));
        type_text(&mut form, "!");
        assert_eq!(form.title_text(), "Buy milk");
        assert_eq!(form.description_text(), "one\ntwo!");
    }

    #[test]
    fn name_input_edits_one_line() {
        let mut input = NameInput::new("  Home \n office ", "Project name");
        assert_eq!(input.text(), "Home office");
        assert!(input.input(key(KeyCode::Char('!'))));
        assert_eq!(input.text(), "Home office!");
        assert!(input.input(key(KeyCode::Backspace)));

        // Nothing that would add a line or a tab is accepted.
        for refused in [
            key(KeyCode::Enter),
            key(KeyCode::Tab),
            key(KeyCode::Char('\n')),
            ctrl('m'),
        ] {
            assert!(!input.input(refused));
        }
        assert_eq!(input.area.lines().len(), 1);
        assert_eq!(input.text(), "Home office");

        // Moving the cursor is not a change.
        assert!(!input.input(key(KeyCode::Left)));
    }

    #[test]
    fn name_input_stops_at_the_longest_project_name() {
        let mut input = NameInput::new("", "");
        for _ in 0..MAX_PROJECT_NAME + 10 {
            input.input(key(KeyCode::Char('ö')));
        }
        assert_eq!(input.text().chars().count(), MAX_PROJECT_NAME);
        // Deleting still works when the field is full.
        assert!(input.input(key(KeyCode::Backspace)));
        assert!(input.input(key(KeyCode::Char('x'))));
        assert!(!input.input(key(KeyCode::Char('y'))));
    }
}
