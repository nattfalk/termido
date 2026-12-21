//! The title + description editor used by the New and Edit popups.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Modifier, Style};
use ratatui_textarea::{CursorMove, TextArea, WrapMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Description,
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

pub struct Form {
    pub title: TextArea<'static>,
    pub description: TextArea<'static>,
    pub focus: Field,
    /// Validation or save error shown inside the popup.
    pub error: Option<String>,
    initial_title: String,
    initial_description: String,
}

impl Form {
    pub fn new(title: &str, description: &str) -> Self {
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

        let mut form = Self {
            title: title_area,
            description: description_area,
            focus: Field::Title,
            error: None,
            initial_title: String::new(),
            initial_description: String::new(),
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

    /// True when saving would change something.
    pub fn is_dirty(&self) -> bool {
        self.title_text() != self.initial_title
            || self.description_text() != self.initial_description
    }

    fn set_focus(&mut self, focus: Field) {
        self.focus = focus;
        // Each text area draws its own cursor; show it only in the focused one.
        let visible = Style::default().add_modifier(Modifier::REVERSED);
        let hidden = Style::default();
        let (title, description) = match focus {
            Field::Title => (visible, hidden),
            Field::Description => (hidden, visible),
        };
        self.title.set_cursor_style(title);
        self.description.set_cursor_style(description);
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
                let other = match self.focus {
                    Field::Title => Field::Description,
                    Field::Description => Field::Title,
                };
                self.set_focus(other);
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
        }
        FormOutcome::Continue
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

    #[test]
    fn typing_fills_title_then_enter_moves_to_description() {
        let mut form = Form::new("", "");
        type_text(&mut form, "Buy milk");
        assert_eq!(form.focus, Field::Title);
        form.handle_key(key(KeyCode::Enter));
        assert_eq!(form.focus, Field::Description);
        assert_eq!(form.title_text(), "Buy milk");
    }

    #[test]
    fn description_keeps_line_breaks() {
        let mut form = Form::new("", "");
        form.handle_key(key(KeyCode::Tab));
        type_text(&mut form, "line one");
        form.handle_key(key(KeyCode::Enter));
        type_text(&mut form, "line two");
        assert_eq!(form.description_text(), "line one\nline two");
        assert_eq!(form.title_text(), "");
    }

    #[test]
    fn title_never_gets_a_line_break() {
        let mut form = Form::new("", "");
        type_text(&mut form, "a");
        form.handle_key(ctrl('m'));
        form.handle_key(key(KeyCode::Char('\n')));
        type_text(&mut form, "b");
        assert_eq!(form.title.lines().len(), 1);
        assert_eq!(form.title_text(), "ab");
    }

    #[test]
    fn tab_and_shift_tab_switch_fields() {
        let mut form = Form::new("", "");
        form.handle_key(key(KeyCode::Tab));
        assert_eq!(form.focus, Field::Description);
        form.handle_key(key(KeyCode::BackTab));
        assert_eq!(form.focus, Field::Title);
        // Tab must not insert anything.
        assert!(!form.is_dirty());
    }

    #[test]
    fn save_requires_a_title() {
        let mut form = Form::new("", "");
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
        let mut form = Form::new("", "");
        type_text(&mut form, "   ");
        assert_eq!(form.handle_key(ctrl('s')), FormOutcome::Continue);
    }

    #[test]
    fn escape_cancels() {
        let mut form = Form::new("", "");
        assert_eq!(form.handle_key(key(KeyCode::Esc)), FormOutcome::Cancel);
    }

    #[test]
    fn dirty_tracks_real_changes_only() {
        let mut form = Form::new("Buy milk", "Two liters\nOrganic");
        assert!(!form.is_dirty());
        assert_eq!(form.description_text(), "Two liters\nOrganic");
        type_text(&mut form, "!");
        assert!(form.is_dirty());
        form.handle_key(key(KeyCode::Backspace));
        assert!(!form.is_dirty());
    }

    #[test]
    fn editing_starts_with_the_cursor_at_the_end() {
        let mut form = Form::new("Buy", "one\ntwo");
        type_text(&mut form, " milk");
        form.handle_key(key(KeyCode::Tab));
        type_text(&mut form, "!");
        assert_eq!(form.title_text(), "Buy milk");
        assert_eq!(form.description_text(), "one\ntwo!");
    }
}
