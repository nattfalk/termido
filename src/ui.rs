//! Rendering. Reads the app state and draws it; never changes tasks.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Padding, Paragraph};
use ratatui_textarea::TextArea;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, Confirm, FormTarget, Mode, NameTarget, View};
use crate::db::{DEFAULT_PROJECT, Project, Task};
use crate::form::{Field, Form, NameInput};

/// Marks the row the cursor is on.
pub const CURSOR_ON: &str = "●";
/// Marks every other row.
pub const CURSOR_OFF: &str = "○";

pub const MIN_WIDTH: u16 = 40;
pub const MIN_HEIGHT: u16 = 10;

const ACCENT: Color = Color::Cyan;
/// Columns in front of a title: margin, cursor glyph, two spaces.
const INDENT: usize = 4;

type Command = (&'static str, &'static str);

const MAIN_COMMANDS: &[Command] = &[
    ("New", "n"),
    ("Details", "d"),
    ("Done", "x"),
    ("Remove", "r"),
    ("Reorder", "o"),
    ("History", "h"),
];
const HISTORY_COMMANDS: &[Command] = &[
    ("Details", "d"),
    ("Reopen", "x"),
    ("Remove", "r"),
    ("Main", "m"),
];
/// Shown after the commands of both task views.
const SHARED_COMMANDS: &[Command] = &[("Switch", "p"), ("Projects", "P"), ("Quit", "q")];
const PROJECTS_COMMANDS: &[Command] = &[
    ("New", "n"),
    ("Rename", "e"),
    ("Remove", "r"),
    ("Open", "enter"),
    ("Main", "m"),
    ("Quit", "q"),
];
const REORDER_COMMANDS: &[Command] = &[("Move", "up/down"), ("Save", "enter"), ("Cancel", "esc")];

fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

fn accent() -> Style {
    Style::new().fg(ACCENT)
}

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let row = Rect {
            y: area.y + area.height / 2,
            height: area.height.min(1),
            ..area
        };
        let message = Paragraph::new("Terminal too small").alignment(Alignment::Center);
        frame.render_widget(message, row);
        return;
    }

    let commands: &[&[Command]] = match (&app.mode, app.view) {
        (Mode::Reorder { .. }, _) => &[REORDER_COMMANDS],
        (_, View::Main) => &[MAIN_COMMANDS, SHARED_COMMANDS],
        (_, View::History) => &[HISTORY_COMMANDS, SHARED_COMMANDS],
        (_, View::Projects) => &[PROJECTS_COMMANDS],
    };
    // While a popup is open the list commands are inactive, so they are dimmed.
    let popup_open = !matches!(app.mode, Mode::List | Mode::Reorder { .. });
    let footer = footer_lines(commands, area.width as usize, popup_open);

    // The second row stays empty to set the header off from the list.
    let [header_area, _, list_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(footer.len() as u16),
    ])
    .areas(area);

    draw_header(frame, app, header_area);
    draw_list(frame, app, list_area);
    frame.render_widget(Paragraph::new(footer), footer_area);

    match &app.mode {
        Mode::List | Mode::Reorder { .. } => {}
        Mode::Details { id, scroll } => draw_details(frame, app, *id, *scroll, area),
        Mode::Form { form, target } => draw_form(frame, form, *target, area),
        Mode::ProjectName {
            input,
            target,
            error,
        } => draw_project_name(frame, input, *target, error.as_deref(), area),
        Mode::Picker { filter, cursor } => draw_picker(frame, app, filter, *cursor, area),
        Mode::Confirm(Confirm::Remove { title, .. }) => {
            // Leave room for the popup frame and the words around the title.
            let room = (area.width as usize).saturating_sub(24);
            let question = format!("Remove \"{}\"?", truncate(&one_line(title), room));
            draw_confirm(frame, &question, area);
        }
        Mode::Confirm(Confirm::RemoveProject { name, tasks, .. }) => {
            let tail = match tasks {
                0 => "?".to_string(),
                1 => " and its 1 task?".to_string(),
                n => format!(" and its {n} tasks?"),
            };
            // The name gives way, so that the count is never cut off: the
            // popup and its margins take 8 columns and `Remove ""` another 9.
            let room = (area.width as usize).saturating_sub(17 + tail.len());
            let name = truncate(&one_line(name), room);
            draw_confirm(frame, &format!("Remove \"{name}\"{tail}"), area);
        }
        Mode::Confirm(Confirm::Discard { form, target }) => {
            draw_form(frame, form, *target, area);
            draw_confirm(frame, "Discard changes?", area);
        }
    }
}

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    if let Some(error) = &app.error {
        let text = truncate(&format!(" Error: {}", one_line(error)), area.width as usize);
        let style = Style::new().fg(Color::Red).add_modifier(Modifier::BOLD);
        frame.render_widget(Paragraph::new(text).style(style), area);
        return;
    }

    const APP_NAME: &str = " termido";
    const APP_VERSION: &str = concat!(" v", env!("CARGO_PKG_VERSION"));
    let mut title = vec![
        Span::styled(APP_NAME, bold()),
        Span::styled(APP_VERSION, dim()),
    ];
    // Before the first project exists there is nothing else to show.
    let Some(project) = app.project() else {
        frame.render_widget(Paragraph::new(Line::from(title)), area);
        return;
    };

    let view = match (&app.mode, app.view) {
        (Mode::Reorder { .. }, _) => "Reorder",
        (_, View::Main) => "Main",
        (_, View::History) => "History",
        (_, View::Projects) => "Projects",
    };
    let count = match (app.view, app.projects.len()) {
        (View::Main, _) => format!("{} open", app.open.len()),
        (View::History, _) => format!("{} done", app.done.len()),
        (View::Projects, 1) => "1 project".to_string(),
        (View::Projects, n) => format!("{n} projects"),
    };
    let [left, right] = Layout::horizontal([
        Constraint::Min(0),
        Constraint::Length(count.len() as u16 + 1),
    ])
    .areas(area);

    if app.view == View::Projects {
        title.push(Span::raw("  "));
    } else {
        const SEPARATOR: &str = " / ";
        // A long project name gives way to the view name and the count, but
        // the version is left out before the name is shortened.
        let taken = APP_NAME.len() + 2 + SEPARATOR.len() + view.len() + 2;
        let room = (left.width as usize).saturating_sub(taken).max(1);
        let name = one_line(&project.name);
        if name.width() + APP_VERSION.len() > room {
            title.pop();
        }
        let name = truncate(&name, room);
        title.push(Span::raw("  "));
        title.push(Span::styled(name, accent().add_modifier(Modifier::BOLD)));
        title.push(Span::styled(SEPARATOR, dim()));
    }
    title.push(Span::styled(view, accent()));
    frame.render_widget(Paragraph::new(Line::from(title)), left);
    frame.render_widget(Paragraph::new(Span::styled(count, dim())), right);
}

fn draw_list(frame: &mut Frame, app: &App, area: Rect) {
    let Some(current) = app.project() else {
        return;
    };
    let cursor = app.cursor();
    let width = area.width as usize;

    let (items, offset): (Vec<ListItem>, _) = if app.view == View::Projects {
        // Counts are right-aligned so that they form columns.
        let digits = |count: fn(&Project) -> usize| {
            let most = app.projects.iter().map(count).max().unwrap_or(0);
            most.to_string().len()
        };
        let (open_width, done_width) = (digits(|p| p.open), digits(|p| p.done));
        let items = app.projects.iter().enumerate().map(|(index, project)| {
            let counts = format!(
                "{:>open_width$} open  {:>done_width$} done",
                project.open, project.done
            );
            let is_current = project.id == current.id;
            ListItem::new(project_line(
                project,
                index == cursor,
                is_current,
                &counts,
                width,
            ))
        });
        (items.collect(), &app.projects_offset)
    } else {
        let tasks = app.tasks();
        if tasks.is_empty() {
            let text = match app.view {
                View::History => "Nothing completed yet.",
                _ => "No tasks yet. Press n to create one.",
            };
            let row = Rect {
                y: area.y + area.height / 2,
                height: area.height.min(1),
                ..area
            };
            let message = Paragraph::new(Span::styled(text, dim())).alignment(Alignment::Center);
            frame.render_widget(message, row);
            return;
        }
        let reordering = matches!(app.mode, Mode::Reorder { .. });
        let items = tasks.iter().enumerate().map(|(index, task)| {
            let mut lines = task_lines(task, index == cursor, reordering, width);
            // An empty row sets the task off from the next one.
            lines.push(Line::default());
            ListItem::new(lines)
        });
        let offset = match app.view {
            View::History => &app.history_offset,
            _ => &app.main_offset,
        };
        (items.collect(), offset)
    };

    // The scroll position is remembered between frames so that the list only
    // scrolls when the cursor would otherwise leave the screen.
    let mut state = ListState::default()
        .with_offset(offset.get())
        .with_selected(Some(cursor));
    frame.render_stateful_widget(List::new(items), area, &mut state);
    offset.set(state.offset());
}

/// One project as a single row: marker and name on the left, `counts` at
/// the right edge.
fn project_line(
    project: &Project,
    selected: bool,
    current: bool,
    counts: &str,
    width: usize,
) -> Line<'static> {
    const CURRENT: &str = "  (current)";
    let (glyph, glyph_style, name_style) = if selected {
        (CURSOR_ON, accent(), bold())
    } else {
        (CURSOR_OFF, dim(), Style::new())
    };
    let note = if current { CURRENT } else { "" };
    // Between the name and the counts: the note, a gap of two, and one
    // column of margin at the right edge.
    let fixed = INDENT + note.len() + 2 + counts.width() + 1;
    let name = truncate(&one_line(&project.name), width.saturating_sub(fixed).max(1));
    let gap = width.saturating_sub(fixed + name.width()) + 2;
    Line::from(vec![
        Span::raw(" "),
        Span::styled(glyph, glyph_style),
        Span::raw("  "),
        Span::styled(name, name_style),
        Span::styled(note, dim()),
        Span::raw(" ".repeat(gap)),
        Span::styled(counts.to_string(), dim()),
    ])
}

/// One task as at most two rows: marker + title, then a capped description.
fn task_lines(task: &Task, selected: bool, reordering: bool, width: usize) -> Vec<Line<'static>> {
    let (glyph, glyph_style) = if selected {
        (CURSOR_ON, accent())
    } else {
        (CURSOR_OFF, dim())
    };
    let title_style = match (selected, reordering) {
        (true, true) => bold().add_modifier(Modifier::REVERSED),
        (true, false) => bold(),
        (false, _) => Style::new(),
    };

    // History rows show the completion date at the right edge.
    let date = task
        .completed
        .as_deref()
        .map(|stamp| stamp.get(..10).unwrap_or(stamp).to_string());
    let date_room = date.as_ref().map_or(0, |d| d.width() + 2);
    let title = truncate(
        &one_line(&task.title),
        width.saturating_sub(INDENT + date_room + 1),
    );

    let mut spans = vec![
        Span::raw(" "),
        Span::styled(glyph, glyph_style),
        Span::raw("  "),
    ];
    let title_width = title.width();
    spans.push(Span::styled(title, title_style));
    if let Some(date) = date {
        let gap = width.saturating_sub(INDENT + title_width + date.width() + 1);
        spans.push(Span::raw(" ".repeat(gap)));
        spans.push(Span::styled(date, dim()));
    }
    let mut lines = vec![Line::from(spans)];

    let preview = one_line(&task.description);
    if !preview.is_empty() {
        let preview = truncate(&preview, width.saturating_sub(INDENT + 1));
        lines.push(Line::from(vec![
            Span::raw(" ".repeat(INDENT)),
            Span::styled(preview, dim()),
        ]));
    }
    lines
}

/// Lays the commands out as "Label (key)". They share one row when the
/// terminal is wide enough for all of them. Otherwise every group starts a
/// row of its own, and a group that is still too wide wraps.
fn footer_lines(groups: &[&[Command]], width: usize, dimmed: bool) -> Vec<Line<'static>> {
    let (label_style, key_style) = if dimmed {
        (dim(), dim())
    } else {
        (Style::new(), accent())
    };
    let command_width = |(label, key): &Command| label.len() + key.len() + 3;
    // One column of margin, then the commands with two spaces between them.
    let one_row: usize = groups
        .iter()
        .flat_map(|group| group.iter())
        .map(|command| command_width(command) + 2)
        .sum();
    let fits_one_row = one_row.saturating_sub(1) <= width;

    let mut lines = Vec::new();
    let mut spans = vec![Span::raw(" ")];
    let mut used = 1;
    for (group_index, group) in groups.iter().enumerate() {
        for (index, command) in group.iter().enumerate() {
            let (label, key) = command;
            let line_started = used > 1;
            let new_group = !fits_one_row && index == 0 && group_index > 0;
            if line_started && (new_group || used + 2 + command_width(command) > width) {
                lines.push(Line::from(std::mem::replace(
                    &mut spans,
                    vec![Span::raw(" ")],
                )));
                used = 1;
            } else if line_started {
                spans.push(Span::raw("  "));
                used += 2;
            }
            spans.push(Span::styled(*label, label_style));
            spans.push(Span::styled(format!(" ({key})"), key_style));
            used += command_width(command);
        }
    }
    lines.push(Line::from(spans));
    lines
}

fn popup_width(area: Rect) -> u16 {
    (area.width * 7 / 10)
        .clamp(46, 80)
        .min(area.width.saturating_sub(2))
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// Empties the area a popup is about to be drawn in.
///
/// A double-width character that starts in the column just left of the popup
/// reaches one column into it, and the terminal would draw it over the
/// popup's border. Such a character is blanked as well.
fn clear_popup(frame: &mut Frame, popup: Rect) {
    frame.render_widget(Clear, popup);
    let Some(left) = popup.x.checked_sub(1) else {
        return;
    };
    let buffer = frame.buffer_mut();
    for y in popup.top()..popup.bottom() {
        if let Some(cell) = buffer.cell_mut((left, y))
            && cell.symbol().width() > 1
        {
            cell.set_symbol(" ");
        }
    }
}

/// A bordered popup frame with its key hints on the bottom border.
fn popup_block(title: &'static str, hints: &[(&'static str, &'static str)]) -> Block<'static> {
    let mut spans = vec![Span::raw(" ")];
    for (index, (key, action)) in hints.iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(*key, accent()));
        spans.push(Span::raw(format!(" {action}")));
    }
    spans.push(Span::raw(" "));
    Block::bordered()
        .title(Span::styled(title, bold()))
        .title_bottom(Line::from(spans).right_aligned())
        .padding(Padding::horizontal(1))
}

fn draw_details(frame: &mut Frame, app: &App, id: i64, scroll: u16, area: Rect) {
    let Some(task) = app.task(id) else {
        return;
    };
    let width = popup_width(area);
    // Two border columns and one column of padding on each side.
    let text_width = width.saturating_sub(4) as usize;

    let mut lines: Vec<Line> = wrap_text(&task.title, text_width)
        .into_iter()
        .map(|line| Line::styled(line, bold()))
        .collect();
    lines.push(Line::default());
    if task.description.trim().is_empty() {
        lines.push(Line::styled("No description", dim()));
    } else {
        lines.extend(
            wrap_text(&task.description, text_width)
                .into_iter()
                .map(Line::from),
        );
    }

    // Rows that are not content: two borders, a spacer and the dates.
    const CHROME: u16 = 4;
    let height = (lines.len() as u16 + CHROME)
        .max(8)
        .min(area.height.saturating_sub(2));
    let popup = centered(area, width, height);
    let max_scroll = (lines.len() as u16).saturating_sub(height.saturating_sub(CHROME));
    // Tell the key handler how far this popup can scroll.
    app.details_max_scroll.set(max_scroll);
    let scroll = scroll.min(max_scroll);

    let mut hints = vec![("e", "edit"), ("Esc", "close")];
    if max_scroll > 0 {
        hints.insert(0, ("j/k", "scroll"));
    }
    let block = popup_block(" Details ", &hints);
    let inner = block.inner(popup);
    clear_popup(frame, popup);
    frame.render_widget(block, popup);

    let [content_area, spacer_area, dates_area] = Layout::vertical([
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), content_area);
    if scroll < max_scroll {
        let more = Paragraph::new(Span::styled("-- more --", dim())).alignment(Alignment::Center);
        frame.render_widget(more, spacer_area);
    }

    let mut dates = format!("Created {}", task.created);
    if let Some(completed) = &task.completed {
        dates.push_str(&format!("   Completed {completed}"));
    }
    let dates = truncate(&dates, dates_area.width as usize);
    frame.render_widget(Paragraph::new(Span::styled(dates, dim())), dates_area);
}

fn draw_form(frame: &mut Frame, form: &Form, target: FormTarget, area: Rect) {
    let popup = centered(area, popup_width(area), 16);
    let title = match target {
        FormTarget::New => " New task ",
        FormTarget::Edit(_) => " Edit task ",
    };
    let block = popup_block(
        title,
        &[("Tab", "next"), ("Ctrl+S", "save"), ("Esc", "cancel")],
    );
    let inner = block.inner(popup);
    clear_popup(frame, popup);
    frame.render_widget(block, popup);

    let [title_area, description_area, project_area, message_area] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    draw_project_choice(frame, form, project_area);
    draw_field(
        frame,
        "Title",
        &form.title,
        form.focus == Field::Title,
        title_area,
    );
    draw_field(
        frame,
        "Description",
        &form.description,
        form.focus == Field::Description,
        description_area,
    );
    if let Some(error) = &form.error {
        let text = truncate(error, message_area.width as usize);
        let style = Style::new().fg(Color::Red);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), message_area);
    }
}

/// The form's Project row: the chosen project, between arrows when there
/// are others to choose from.
fn draw_project_choice(frame: &mut Frame, form: &Form, area: Rect) {
    const LABEL: &str = "Project";
    let focused = form.focus == Field::Project;
    let (label_style, arrow_style, name_style) = if focused {
        (accent().add_modifier(Modifier::BOLD), accent(), bold())
    } else {
        (dim(), dim(), Style::new())
    };
    // The label lines up with the text inside the boxes above it.
    let mut spans = vec![
        Span::raw(" "),
        Span::styled(LABEL, label_style),
        Span::raw("  "),
    ];
    // Margin, label, gap and both arrows.
    let room = (area.width as usize).saturating_sub(LABEL.len() + 7);
    let name = truncate(&one_line(form.project_name()), room.max(1));
    if form.has_project_choice() {
        spans.push(Span::styled("< ", arrow_style));
        spans.push(Span::styled(name, name_style));
        spans.push(Span::styled(" >", arrow_style));
    } else {
        spans.push(Span::styled(name, name_style));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// The popup that asks for a project name.
fn draw_project_name(
    frame: &mut Frame,
    input: &NameInput,
    target: NameTarget,
    error: Option<&str>,
    area: Rect,
) {
    let (title, hints) = match target {
        NameTarget::First => (" First project ", [("Enter", "create"), ("Esc", "quit")]),
        NameTarget::New => (" New project ", [("Enter", "create"), ("Esc", "cancel")]),
        NameTarget::Rename(_) => (" Rename project ", [("Enter", "save"), ("Esc", "cancel")]),
    };
    let popup = centered(area, popup_width(area).min(60), 6);
    let block = popup_block(title, &hints);
    let inner = block.inner(popup);
    clear_popup(frame, popup);
    frame.render_widget(block, popup);

    let [field_area, message_area] =
        Layout::vertical([Constraint::Length(3), Constraint::Length(1)]).areas(inner);
    draw_field(frame, "Name", &input.area, true, field_area);

    let room = message_area.width as usize;
    let message = match (error, target) {
        (Some(error), _) => Span::styled(truncate(error, room), Style::new().fg(Color::Red)),
        (None, NameTarget::First) => {
            let note = format!("Leave empty to call it {DEFAULT_PROJECT}");
            Span::styled(truncate(&note, room), dim())
        }
        (None, _) => return,
    };
    frame.render_widget(Paragraph::new(message), message_area);
}

/// The popup for switching to another project: a filter and the projects
/// that match it.
fn draw_picker(frame: &mut Frame, app: &App, filter: &NameInput, cursor: usize, area: Rect) {
    let matches = app.matching_projects(&filter.text());
    // Borders and the filter take five rows. The height follows the number
    // of projects, not of matches, so that it holds still while typing.
    let rows = app.projects.len().clamp(1, 10) as u16;
    let height = (rows + 5).min(area.height.saturating_sub(2));
    let popup = centered(area, popup_width(area).min(60), height);
    let block = popup_block(
        " Switch project ",
        &[("Enter", "switch"), ("Esc", "cancel")],
    );
    let inner = block.inner(popup);
    clear_popup(frame, popup);
    frame.render_widget(block, popup);

    let [filter_area, list_area] =
        Layout::vertical([Constraint::Length(3), Constraint::Min(0)]).areas(inner);
    draw_field(frame, "Filter", &filter.area, true, filter_area);

    if matches.is_empty() {
        let message = Paragraph::new(Span::styled("No project matches", dim()));
        frame.render_widget(message.alignment(Alignment::Center), list_area);
        return;
    }
    let cursor = cursor.min(matches.len() - 1);
    let current = app.project().map(|project| project.id);
    let width = list_area.width as usize;
    let items = matches.iter().enumerate().map(|(index, project)| {
        let counts = format!("{} open", project.open);
        let is_current = Some(project.id) == current;
        ListItem::new(project_line(
            project,
            index == cursor,
            is_current,
            &counts,
            width,
        ))
    });
    let mut state = ListState::default().with_selected(Some(cursor));
    frame.render_stateful_widget(List::new(items.collect::<Vec<_>>()), list_area, &mut state);
}

fn draw_field(frame: &mut Frame, label: &'static str, text: &TextArea, focused: bool, area: Rect) {
    let (border, label_style) = if focused {
        (accent(), accent().add_modifier(Modifier::BOLD))
    } else {
        (dim(), dim())
    };
    let block = Block::bordered()
        .border_style(border)
        .title(Span::styled(label, label_style));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(text, inner);
}

fn draw_confirm(frame: &mut Frame, question: &str, area: Rect) {
    let width = (question.width() as u16 + 6).clamp(30, area.width.saturating_sub(4));
    let popup = centered(area, width, 5);
    let block = popup_block(" Confirm ", &[("y", "yes"), ("n", "no")]);
    let inner = block.inner(popup);
    clear_popup(frame, popup);
    frame.render_widget(block, popup);

    let row = Rect {
        y: inner.y + inner.height / 2,
        height: inner.height.min(1),
        ..inner
    };
    let text = truncate(question, inner.width as usize);
    frame.render_widget(Paragraph::new(text).alignment(Alignment::Center), row);
}

/// Folds line breaks, tabs and repeated spaces into single spaces.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Shortens `text` to at most `max_width` terminal columns, ending in an
/// ellipsis when something was cut.
pub fn truncate(text: &str, max_width: usize) -> String {
    if text.width() <= max_width {
        return text.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let char_width = ch.width().unwrap_or(0);
        if used + char_width > max_width - 1 {
            break;
        }
        out.push(ch);
        used += char_width;
    }
    let mut out = out.trim_end().to_string();
    out.push('…');
    out
}

/// Word-wraps `text` to `width` columns, keeping its own line breaks and
/// splitting words that are longer than a whole row.
pub fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows = Vec::new();
    for paragraph in text.lines() {
        let paragraph = paragraph.replace('\t', "    ");
        let mut row = String::new();
        let mut at_row_start = true;
        for word in paragraph.split(' ') {
            let candidate_width = row.width() + usize::from(!at_row_start) + word.width();
            if candidate_width <= width {
                if !at_row_start {
                    row.push(' ');
                }
                row.push_str(word);
                at_row_start = false;
                continue;
            }
            if !at_row_start {
                rows.push(std::mem::take(&mut row));
            }
            // The word starts a new row; break it up if it is wider than one.
            let mut row_width = 0;
            for ch in word.chars() {
                let char_width = ch.width().unwrap_or(0);
                if row_width + char_width > width && !row.is_empty() {
                    rows.push(std::mem::take(&mut row));
                    row_width = 0;
                }
                row.push(ch);
                row_width += char_width;
            }
            at_row_start = false;
        }
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::KeyCode;

    use super::*;
    use crate::app::tests::{add_project, app_with, ctrl, fresh_app, key, press, switch_to};

    /// Draws the app into an off-screen terminal and returns its rows as text.
    fn render(app: &App, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
                row.trim_end().to_string()
            })
            .collect()
    }

    fn count(rows: &[String], needle: &str) -> usize {
        rows.iter().map(|row| row.matches(needle).count()).sum()
    }

    fn has(rows: &[String], needle: &str) -> bool {
        rows.iter().any(|row| row.contains(needle))
    }

    /// The left part of the header: the app name and version, then `rest`.
    fn header(rest: &str) -> String {
        format!(" termido v{}  {rest}", env!("CARGO_PKG_VERSION"))
    }

    /// Adds a task through the real New form.
    fn add(app: &mut App, title: &str, description_lines: &[&str]) {
        press(app, "n");
        press(app, title);
        app.handle_key(key(KeyCode::Tab));
        for (index, line) in description_lines.iter().enumerate() {
            if index > 0 {
                app.handle_key(key(KeyCode::Enter));
            }
            press(app, line);
        }
        app.handle_key(ctrl('s'));
    }

    #[test]
    fn list_separates_tasks_and_has_one_filled_circle() {
        let mut app = app_with(&[]);
        add(&mut app, "Renew passport", &[]);
        add(
            &mut app,
            "Call the plumber",
            &["Kitchen sink", "is leaking"],
        );
        add(&mut app, "Buy milk", &["Two liters"]);

        let rows = render(&app, 80, 24);
        // Project and view on the left, count on the right with a one-column
        // margin.
        assert_eq!(rows[0], format!("{:<73}3 open", header("Work / Main")));
        assert_eq!(rows[0].width(), 79);
        // An empty row below the header and between the tasks. Without a
        // description a task takes a single row.
        assert_eq!(rows[1], "");
        assert_eq!(rows[2], " ○  Renew passport");
        assert_eq!(rows[3], "");
        assert_eq!(rows[4], " ○  Call the plumber");
        assert_eq!(rows[5], "    Kitchen sink is leaking");
        assert_eq!(rows[6], "");
        assert_eq!(rows[7], " ●  Buy milk");
        assert_eq!(rows[8], "    Two liters");
        assert_eq!(rows[9], "");
        assert_eq!(count(&rows, CURSOR_ON), 1);
        assert_eq!(count(&rows, CURSOR_OFF), 2);
    }

    #[test]
    fn filled_circle_follows_the_cursor() {
        let mut app = app_with(&["a", "b", "c"]);
        press(&mut app, "j");
        let rows = render(&app, 80, 24);
        assert_eq!(rows[2], " ○  a");
        assert_eq!(rows[4], " ●  b");
        assert_eq!(rows[6], " ○  c");
    }

    #[test]
    fn long_title_and_description_are_capped_with_an_ellipsis() {
        let mut app = app_with(&[]);
        add(&mut app, &"title ".repeat(30), &[&"word ".repeat(40)]);
        let rows = render(&app, 60, 24);
        assert!(rows[2].ends_with('…'), "{:?}", rows[2]);
        assert!(rows[3].ends_with('…'), "{:?}", rows[3]);
        assert!(rows[2].width() <= 60);
        assert!(rows[3].width() <= 60);
        // Still only two rows for the task.
        assert_eq!(rows[4], "");
    }

    #[test]
    fn footer_lists_main_commands_at_the_bottom() {
        let app = app_with(&["a"]);
        // Too many for one row of 80 columns: the shared commands get their own.
        let rows = render(&app, 80, 24);
        assert_eq!(
            rows[22],
            " New (n)  Details (d)  Done (x)  Remove (r)  Reorder (o)  History (h)"
        );
        assert_eq!(rows[23], " Switch (p)  Projects (P)  Quit (q)");

        // One row as soon as they all fit, and not a column earlier.
        let one_row = " New (n)  Details (d)  Done (x)  Remove (r)  Reorder (o)  History (h)  \
                       Switch (p)  Projects (P)  Quit (q)";
        assert_eq!(one_row.len(), 105);
        assert_eq!(render(&app, 105, 24)[23], one_row);
        assert_eq!(render(&app, 104, 24)[23], rows[23]);
    }

    #[test]
    fn history_swaps_the_commands_and_shows_completion_dates() {
        let mut app = app_with(&["a", "b"]);
        press(&mut app, "xh");
        let rows = render(&app, 80, 24);
        assert!(rows[0].starts_with(&header("Work / History")));
        assert!(rows[0].ends_with("1 done"));
        assert_eq!(rows[22], " Details (d)  Reopen (x)  Remove (r)  Main (m)");
        assert_eq!(rows[23], " Switch (p)  Projects (P)  Quit (q)");
        assert_eq!(
            render(&app, 82, 24)[23],
            " Details (d)  Reopen (x)  Remove (r)  Main (m)  Switch (p)  Projects (P)  Quit (q)"
        );
        let footer = rows[22..].join(" ");
        assert!(!footer.contains("History (h)"));
        assert!(!footer.contains("New (n)"));
        // " ●  a" on the left, "YYYY-MM-DD" at the right edge.
        assert!(rows[2].starts_with(" ●  a"));
        let date = rows[2].rsplit(' ').next().unwrap();
        assert_eq!(date.len(), 10);
        assert!(date.starts_with("20"));
    }

    #[test]
    fn footer_wraps_on_a_narrow_terminal() {
        let app = app_with(&["a"]);
        let rows = render(&app, 40, 12);
        let footer = rows[9..].join(" ");
        assert_eq!(rows[8], "", "three rows are enough");
        for (label, command_key) in MAIN_COMMANDS.iter().chain(SHARED_COMMANDS) {
            assert!(
                footer.contains(&format!("{label} ({command_key})")),
                "{footer}"
            );
        }
        assert!(rows.iter().all(|row| row.width() <= 40));
    }

    #[test]
    fn reorder_mode_shows_its_own_commands() {
        let mut app = app_with(&["a", "b"]);
        press(&mut app, "o");
        let rows = render(&app, 80, 24);
        assert!(rows[0].starts_with(&header("Work / Reorder")));
        assert_eq!(rows[23], " Move (up/down)  Save (enter)  Cancel (esc)");
    }

    #[test]
    fn empty_states() {
        let mut app = app_with(&[]);
        assert!(has(
            &render(&app, 80, 24),
            "No tasks yet. Press n to create one."
        ));
        press(&mut app, "h");
        assert!(has(&render(&app, 80, 24), "Nothing completed yet."));
    }

    #[test]
    fn too_small_terminal_shows_a_message_only() {
        let app = app_with(&["a"]);
        for (width, height) in [(39, 24), (80, 9), (10, 3)] {
            let rows = render(&app, width, height);
            assert!(has(&rows, "Terminal"), "{width}x{height}: {rows:?}");
            assert!(!has(&rows, CURSOR_ON));
        }
    }

    #[test]
    fn long_list_scrolls_to_keep_the_cursor_visible() {
        let titles: Vec<String> = (1..=40).map(|n| format!("task {n}")).collect();
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        let mut app = app_with(&titles);

        press(&mut app, "G");
        let rows = render(&app, 80, 12);
        assert!(has(&rows, "●  task 40"));
        assert_eq!(count(&rows, CURSOR_ON), 1);

        // Moving up inside the visible window must not scroll.
        press(&mut app, "k");
        let rows = render(&app, 80, 12);
        assert!(has(&rows, "●  task 39"));
        assert!(has(&rows, "○  task 40"));

        press(&mut app, "g");
        let rows = render(&app, 80, 12);
        assert_eq!(rows[2], " ●  task 1");
    }

    #[test]
    fn task_under_the_cursor_is_whole_on_the_smallest_terminal() {
        let mut app = app_with(&[]);
        for title in ["first", "second", "third"] {
            add(&mut app, title, &["its description"]);
        }
        for title in ["third", "second", "first"] {
            let rows = render(&app, MIN_WIDTH, MIN_HEIGHT);
            assert_eq!(rows[2], format!(" ●  {title}"));
            assert_eq!(rows[3], "    its description");
            press(&mut app, "k");
        }
    }

    #[test]
    fn details_popup_shows_the_whole_task() {
        let mut app = app_with(&[]);
        add(
            &mut app,
            "Buy milk",
            &["Two liters", "", "Organic if possible"],
        );
        press(&mut app, "d");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, " Details "));
        assert!(has(&rows, "Buy milk"));
        assert!(has(&rows, "Two liters"));
        assert!(has(&rows, "Organic if possible"));
        assert!(has(&rows, "Created 20"));
        assert!(has(&rows, "e edit  Esc close"));
        assert!(!has(&rows, "scroll"));
    }

    #[test]
    fn details_popup_scrolls_long_descriptions() {
        let mut app = app_with(&[]);
        let lines: Vec<String> = (1..=60).map(|n| format!("line {n}")).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        add(&mut app, "Long one", &lines);
        press(&mut app, "d");

        let rows = render(&app, 80, 24);
        assert!(has(&rows, "j/k scroll"));
        assert!(has(&rows, "-- more --"));
        assert!(!has(&rows, "line 60"));
        // Once in the list behind the popup, once as the popup's heading.
        assert_eq!(count(&rows, "Long one"), 2);

        press(&mut app, "G");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, "line 60"));
        assert!(!has(&rows, "-- more --"));
        assert_eq!(count(&rows, "Long one"), 1, "heading scrolled away");

        // Scrolling back up one step at a time works from the clamped position.
        press(&mut app, "k");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, "-- more --"));
        assert!(!has(&rows, "line 60"));
    }

    #[test]
    fn details_wraps_long_lines_instead_of_cutting_them() {
        let mut app = app_with(&[]);
        let sentence = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
        add(&mut app, "Wrap", &[sentence]);
        press(&mut app, "d");
        let text = render(&app, 50, 24).join(" ");
        for word in sentence.split(' ') {
            assert!(text.contains(word), "missing {word}");
        }
    }

    #[test]
    fn new_form_popup_shows_both_fields_and_hints() {
        let mut app = app_with(&["a"]);
        press(&mut app, "n");
        press(&mut app, "Buy milk");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, " New task "));
        assert!(has(&rows, "Title"));
        assert!(has(&rows, "Description"));
        assert!(has(&rows, "Buy milk"));
        assert!(has(&rows, "Tab next  Ctrl+S save  Esc cancel"));

        app.handle_key(ctrl('s'));
        press(&mut app, "n");
        app.handle_key(ctrl('s'));
        assert!(has(&render(&app, 80, 24), "Title is required"));
    }

    #[test]
    fn popups_fit_the_smallest_supported_terminal() {
        let mut app = app_with(&[]);
        add(&mut app, "Buy milk", &["Two liters"]);
        press(&mut app, "d");
        let rows = render(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(has(&rows, "Buy milk"));
        assert!(has(&rows, "e edit  Esc close"));

        press(&mut app, "e");
        let rows = render(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(has(&rows, " Edit task "));
        assert!(has(&rows, "Tab next  Ctrl+S save  Esc cancel"));
        assert!(has(&rows, "Two liters"));
    }

    #[test]
    fn confirm_popups() {
        let mut app = app_with(&["Buy milk"]);
        press(&mut app, "r");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, "Remove \"Buy milk\"?"));
        assert!(has(&rows, "y yes  n no"));

        press(&mut app, "nn");
        press(&mut app, "draft");
        app.handle_key(key(KeyCode::Esc));
        let rows = render(&app, 80, 24);
        assert!(has(&rows, "Discard changes?"));
        // The form stays visible behind the question.
        assert!(has(&rows, " New task "));
    }

    #[test]
    fn nothing_on_screen_is_an_emoji() {
        let mut app = app_with(&[]);
        add(&mut app, "Buy milk", &["Two liters"]);
        add(&mut app, "Call the plumber", &[]);
        let mut screens = vec![render(&app, 80, 24)];
        for keys in ["d", "e"] {
            press(&mut app, keys);
            screens.push(render(&app, 80, 24));
        }
        app.handle_key(key(KeyCode::Esc));
        app.handle_key(key(KeyCode::Esc));
        for keys in ["r", "n", "o", "j"] {
            press(&mut app, keys);
            screens.push(render(&app, 80, 24));
        }
        app.handle_key(key(KeyCode::Enter));
        press(&mut app, "xh");
        screens.push(render(&app, 80, 24));

        // The project screens: picker, Projects view and its popups.
        add_project(&mut app, "Home", &["h1"]);
        for keys in ["p", "h"] {
            press(&mut app, keys);
            screens.push(render(&app, 80, 24));
        }
        app.handle_key(key(KeyCode::Esc));
        for keys in ["P", "n", "x"] {
            press(&mut app, keys);
            screens.push(render(&app, 80, 24));
        }
        app.handle_key(key(KeyCode::Esc));
        for keys in ["e", "k"] {
            press(&mut app, keys);
            screens.push(render(&app, 80, 24));
        }
        app.handle_key(key(KeyCode::Esc));
        press(&mut app, "r");
        assert!(matches!(
            app.mode,
            Mode::Confirm(Confirm::RemoveProject { .. })
        ));
        screens.push(render(&app, 80, 24));
        screens.push(render(&fresh_app(), 80, 24));
        assert_eq!(screens.len(), 17);

        for ch in screens.iter().flatten().flat_map(|row| row.chars()) {
            let code = ch as u32;
            let emoji = (0x1F000..=0x1FAFF).contains(&code)
                || (0x2600..=0x27BF).contains(&code)
                || (0x2B00..=0x2BFF).contains(&code)
                || code == 0xFE0F;
            assert!(!emoji, "emoji-range character on screen: {ch:?}");
        }
    }

    #[test]
    fn wide_characters_stay_inside_the_terminal() {
        let mut app = app_with(&[]);
        add(
            &mut app,
            &"日本語のタイトル".repeat(12),
            &[&"説明文".repeat(40)],
        );
        let mut terminal = Terminal::new(TestBackend::new(50, 12)).unwrap();
        terminal.draw(|frame| draw(frame, &app)).unwrap();
        let buffer = terminal.backend().buffer();
        for y in 2..4 {
            let row: String = (0..50).map(|x| buffer[(x, y)].symbol()).collect();
            assert!(row.contains('…'), "{row:?}");
        }
    }

    #[test]
    fn popups_are_not_overdrawn_by_wide_characters_behind_them() {
        // Titles made of double-width characters, shifted by one column so
        // that a popup edge lands on the second half of a character whatever
        // the popup's position is.
        let mut app = app_with(&[]);
        for prefix in ["", "a"] {
            let title = format!("{prefix}{}", "日本語".repeat(30));
            for _ in 0..6 {
                add(&mut app, &title, &[&title]);
            }
        }

        for width in [60, 61, 80, 81] {
            // Details popup over the list.
            press(&mut app, "d");
            assert_wide_characters_are_whole(&app, width);
            // Edit form over the list.
            press(&mut app, "e");
            assert_wide_characters_are_whole(&app, width);
            // "Discard changes?" over the form.
            press(&mut app, "x");
            app.handle_key(key(KeyCode::Esc));
            assert!(matches!(app.mode, Mode::Confirm(Confirm::Discard { .. })));
            assert_wide_characters_are_whole(&app, width);
            press(&mut app, "y");
            app.handle_key(key(KeyCode::Esc));
            // "Remove ...?" over the list.
            press(&mut app, "r");
            assert!(matches!(app.mode, Mode::Confirm(Confirm::Remove { .. })));
            assert_wide_characters_are_whole(&app, width);
            press(&mut app, "n");
            assert!(matches!(app.mode, Mode::List));
        }

        // The project popups, over the same list and over the Projects view
        // with names of double-width characters.
        for prefix in ["", "a"] {
            add_project(&mut app, &format!("{prefix}{}", "日本語".repeat(13)), &[]);
        }
        for width in [60, 61, 80, 81] {
            press(&mut app, "p");
            assert!(matches!(app.mode, Mode::Picker { .. }));
            assert_wide_characters_are_whole(&app, width);
            app.handle_key(key(KeyCode::Esc));

            press(&mut app, "P");
            assert_wide_characters_are_whole(&app, width);
            for keys in ["n", "e"] {
                press(&mut app, keys);
                assert!(matches!(app.mode, Mode::ProjectName { .. }));
                assert_wide_characters_are_whole(&app, width);
                app.handle_key(key(KeyCode::Esc));
            }
            press(&mut app, "r");
            assert!(matches!(
                app.mode,
                Mode::Confirm(Confirm::RemoveProject { .. })
            ));
            assert_wide_characters_are_whole(&app, width);
            press(&mut app, "nm");
            assert_eq!(app.view, View::Main);
        }
    }

    /// A double-width character owns the column after it. If something else
    /// is drawn in that column, the terminal shows the character and drops
    /// the other cell (for example a popup border). This checks the frame as
    /// drawn, before the backend gets it.
    fn assert_wide_characters_are_whole(app: &App, width: u16) {
        let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
        let mut drawn = None;
        terminal
            .draw(|frame| {
                draw(frame, app);
                drawn = Some(frame.buffer_mut().clone());
            })
            .unwrap();
        let buffer = drawn.unwrap();
        let area = buffer.area;
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right().saturating_sub(1) {
                if buffer[(x, y)].symbol().width() > 1 {
                    let next = buffer[(x + 1, y)].symbol();
                    assert!(
                        next.trim().is_empty(),
                        "width {width}: wide character at column {x}, row {y} is overlapped by {next:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn first_start_shows_only_the_question() {
        let mut app = fresh_app();
        let rows = render(&app, 80, 24);
        assert_eq!(rows[0], header("").trim_end());
        assert!(has(&rows, " First project "));
        assert!(has(&rows, "Name"));
        // The placeholder is the name an empty answer gets.
        assert_eq!(count(&rows, "Default"), 2);
        assert!(has(&rows, "Leave empty to call it Default"));
        assert!(has(&rows, "Enter create  Esc quit"));
        assert!(!has(&rows, "No tasks yet"));
        assert!(!has(&rows, CURSOR_ON));

        press(&mut app, "Garden");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, "Garden"));
        assert_eq!(count(&rows, "Default"), 1, "the placeholder is gone");

        app.handle_key(key(KeyCode::Enter));
        let rows = render(&app, 80, 24);
        assert_eq!(rows[0], format!("{:<73}0 open", header("Garden / Main")));
        assert!(has(&rows, "No tasks yet. Press n to create one."));
    }

    #[test]
    fn header_names_the_project_and_shortens_a_long_name() {
        let mut app = app_with(&["a"]);
        add_project(&mut app, &"Long name ".repeat(4), &["h1"]);
        switch_to(&mut app, "long");
        let rows = render(&app, 80, 24);
        assert!(
            rows[0].starts_with(&header("Long name Long name Long name Long name / Main")),
            "{:?}",
            rows[0]
        );

        // The version is dropped before the name is shortened.
        let rows = render(&app, 70, 24);
        assert!(
            rows[0].starts_with(" termido  Long name Long name Long name Long name / Main"),
            "{:?}",
            rows[0]
        );

        press(&mut app, "xh");
        let rows = render(&app, MIN_WIDTH, 12);
        assert!(
            rows[0].starts_with(" termido  Long name… / History"),
            "{:?}",
            rows[0]
        );
        assert!(rows[0].ends_with(" 1 done"));
        assert_eq!(rows[0].width(), (MIN_WIDTH - 1) as usize);
    }

    #[test]
    fn projects_view_lists_projects_with_their_counts() {
        let mut app = app_with(&["a", "b", "c"]);
        press(&mut app, "x");
        let home = ["h"; 12];
        add_project(&mut app, "Home", &home);
        add_project(&mut app, "Empty one", &[]);
        press(&mut app, "P");

        let rows = render(&app, 80, 24);
        assert_eq!(rows[0], format!("{:<69}3 projects", header("Projects")));
        assert_eq!(rows[2], format!("{:<64} 0 open  0 done", " ○  Empty one"));
        assert_eq!(rows[3], format!("{:<64}12 open  0 done", " ○  Home"));
        assert_eq!(
            rows[4],
            format!("{:<64} 2 open  1 done", " ●  Work  (current)")
        );
        assert_eq!(rows[5], "");
        assert!(rows[2..5].iter().all(|row| row.width() == 79));
        assert_eq!(
            rows[23],
            " New (n)  Rename (e)  Remove (r)  Open (enter)  Main (m)  Quit (q)"
        );
        assert_eq!(count(&rows, CURSOR_ON), 1);
        assert_eq!(count(&rows, CURSOR_OFF), 2);

        // The cursor moves; "(current)" stays with the open project.
        press(&mut app, "k");
        let rows = render(&app, 80, 24);
        assert!(rows[3].starts_with(" ●  Home"));
        assert!(rows[4].starts_with(" ○  Work  (current)"));

        let mut app = app_with(&[]);
        press(&mut app, "P");
        assert!(render(&app, 80, 24)[0].ends_with(" 1 project"));
    }

    #[test]
    fn projects_view_fits_a_narrow_terminal() {
        let mut app = app_with(&["a"]);
        add_project(&mut app, &"x".repeat(40), &["h1"]);
        press(&mut app, "P");
        let rows = render(&app, MIN_WIDTH, 12);
        assert!(rows.iter().all(|row| row.width() <= MIN_WIDTH as usize));
        assert_eq!(rows[2], " ●  Work  (current)      1 open  0 done");
        assert_eq!(rows[3], format!(" ○  {}…  1 open  0 done", "x".repeat(18)));
    }

    #[test]
    fn project_name_popups() {
        let mut app = app_with(&[]);
        add_project(&mut app, "Home", &[]);
        press(&mut app, "Pn");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, " New project "));
        assert!(has(&rows, "Project name"), "placeholder");
        assert!(has(&rows, "Enter create  Esc cancel"));

        press(&mut app, "home");
        app.handle_key(key(KeyCode::Enter));
        let rows = render(&app, 80, 24);
        assert!(has(&rows, "There is already a project named \"Home\""));
        app.handle_key(key(KeyCode::Esc));

        press(&mut app, "e");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, " Rename project "));
        assert!(has(&rows, "Enter save  Esc cancel"));
        // In the list behind the popup and in the popup's field.
        assert_eq!(count(&rows, "Work"), 2);

        // All of it fits the smallest terminal.
        let rows = render(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(has(&rows, " Rename project "));
        assert!(has(&rows, "Enter save  Esc cancel"));
        assert!(has(&rows, "│Work"));
    }

    #[test]
    fn picker_lists_the_projects_that_match() {
        let mut app = app_with(&["a", "b"]);
        add_project(&mut app, "Home", &["h1"]);
        add_project(&mut app, "Workshop", &[]);
        press(&mut app, "p");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, " Switch project "));
        assert!(has(&rows, "Filter"));
        assert!(has(&rows, "Type to filter"));
        assert!(has(&rows, "Enter switch  Esc cancel"));
        assert!(has(&rows, "○  Home"));
        assert!(has(&rows, "●  Work  (current)"));
        assert!(has(&rows, "○  Workshop"));
        assert!(has(&rows, "2 open"));
        // The task list behind the popup is dimmed, not replaced.
        assert!(rows[0].starts_with(&header("Work / Main")));

        press(&mut app, "sho");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, "●  Workshop"));
        assert!(!has(&rows, "Home"));
        assert!(!has(&rows, "(current)"));

        press(&mut app, "zz");
        assert!(has(&render(&app, 80, 24), "No project matches"));
    }

    #[test]
    fn picker_scrolls_and_fits_the_smallest_terminal() {
        let mut app = app_with(&[]);
        for n in 1..=30 {
            add_project(&mut app, &format!("Project {n:02}"), &[]);
        }
        press(&mut app, "p");
        let rows = render(&app, 80, 24);
        // "Work" sorts last and is the current project: scrolled into view.
        assert!(has(&rows, "●  Work  (current)"));
        assert_eq!(count(&rows, CURSOR_ON), 1);
        assert_eq!(count(&rows, CURSOR_OFF), 9, "ten projects at a time");

        for _ in 0..40 {
            app.handle_key(key(KeyCode::Up));
        }
        assert!(has(&render(&app, 80, 24), "●  Project 01"));

        let rows = render(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(has(&rows, " Switch project "));
        assert!(has(&rows, "Enter switch  Esc cancel"));
        assert!(has(&rows, "●  Project 01"));
    }

    #[test]
    fn form_shows_the_project_and_lets_it_be_changed() {
        // With one project there is nothing to choose: no arrows.
        let mut app = app_with(&["a"]);
        press(&mut app, "n");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, "Project  Work"));
        assert!(!has(&rows, "< Work >"));
        app.handle_key(key(KeyCode::Esc));

        add_project(&mut app, "Home", &[]);
        press(&mut app, "de");
        let rows = render(&app, 80, 24);
        assert!(has(&rows, " Edit task "));
        assert!(has(&rows, "Project  < Work >"));
        app.handle_key(key(KeyCode::BackTab));
        app.handle_key(key(KeyCode::Left));
        assert!(has(&render(&app, 80, 24), "Project  < Home >"));

        // The row is there on the smallest terminal too.
        let rows = render(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(has(&rows, "Project  < Home >"));
        assert!(has(&rows, "Tab next  Ctrl+S save  Esc cancel"));
    }

    #[test]
    fn remove_project_question_states_the_task_count() {
        let mut app = app_with(&["a"]);
        add_project(&mut app, "Home", &["h1", "h2"]);
        add_project(&mut app, "Idle", &[]);
        add_project(&mut app, "Solo", &["s1"]);
        press(&mut app, "Pgr");
        assert!(has(
            &render(&app, 80, 24),
            "Remove \"Home\" and its 2 tasks?"
        ));
        press(&mut app, "njr");
        assert!(has(&render(&app, 80, 24), "Remove \"Idle\"?"));
        press(&mut app, "njr");
        assert!(has(
            &render(&app, 80, 24),
            "Remove \"Solo\" and its 1 task?"
        ));

        // On a narrow terminal the name is shortened, never the count.
        press(&mut app, "n");
        add_project(&mut app, "A project with a long name", &["1", "2", "3"]);
        press(&mut app, "gr");
        let rows = render(&app, MIN_WIDTH, 12);
        assert!(
            has(&rows, "Remove \"A pro…\" and its 3 tasks?"),
            "{rows:#?}"
        );
    }

    #[test]
    fn truncate_respects_display_width() {
        assert_eq!(truncate("hello", 10), "hello");
        assert_eq!(truncate("hello", 5), "hello");
        assert_eq!(truncate("hello world", 8), "hello w…");
        assert_eq!(truncate("hello world", 7), "hello…");
        assert_eq!(truncate("hello", 1), "…");
        assert_eq!(truncate("hello", 0), "");
        // Each of these characters is two columns wide.
        assert_eq!(truncate("日本語日本語", 7), "日本語…");
        assert_eq!(truncate("日本語日本語", 6), "日本…");
    }

    #[test]
    fn one_line_folds_whitespace() {
        assert_eq!(one_line("a\nb\t c   d\n\n"), "a b c d");
        assert_eq!(one_line("  \n "), "");
    }

    #[test]
    fn wrap_text_wraps_words_and_keeps_line_breaks() {
        assert_eq!(wrap_text("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap_text("one\n\ntwo", 10), ["one", "", "two"]);
        assert_eq!(wrap_text("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap_text("ab abcdefgh", 4), ["ab", "abcd", "efgh"]);
        assert_eq!(wrap_text("  indented", 20), ["  indented"]);
        assert_eq!(wrap_text("exactly10!", 10), ["exactly10!"]);
        assert!(wrap_text("", 10).is_empty());
        for row in wrap_text(&"word ".repeat(50), 17) {
            assert!(row.width() <= 17, "{row:?}");
        }
    }
}
