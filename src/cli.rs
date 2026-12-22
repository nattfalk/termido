//! Plain-text output for `termido -l`, printed without opening the app.

use std::io::Write;

use anyhow::Result;

use crate::db::{Project, Store, Task};

/// Prints open tasks as a numbered list, at most `limit` of them (all when
/// `limit` is `None`).
///
/// With a `project`, these are its tasks in the order of the Main view.
/// Without one, they are the most recently created tasks of all projects,
/// each title led by the name of its project.
pub fn print_list(
    store: &Store,
    limit: Option<usize>,
    project: Option<&Project>,
    out: &mut impl Write,
) -> Result<()> {
    // Each entry is the heading after the number, and the task itself.
    let entries: Vec<(String, Task)> = match project {
        Some(project) => {
            let mut tasks = store.list_open(project.id)?;
            tasks.truncate(limit.unwrap_or(usize::MAX));
            let titled = tasks.into_iter().map(|task| (clean(&task.title), task));
            titled.collect()
        }
        None => {
            let tasks = store.list_latest_open(limit)?.into_iter();
            let titled = tasks.map(|(project, task)| {
                (
                    format!("{} - {}", clean(&project), clean(&task.title)),
                    task,
                )
            });
            titled.collect()
        }
    };

    if entries.is_empty() {
        // `-l 0` asks for nothing and gets nothing.
        if limit != Some(0) {
            match project {
                Some(project) => writeln!(out, "No open tasks in {}.", clean(&project.name))?,
                None => writeln!(out, "No open tasks.")?,
            }
        }
        return Ok(());
    }

    // Right-align the numbers so titles line up past nine tasks.
    let number_width = entries.len().to_string().len();
    let indent = " ".repeat(number_width + 2);
    for (index, (heading, task)) in entries.iter().enumerate() {
        writeln!(out, "{:>number_width$}. {heading}", index + 1)?;
        for line in task.description.trim_end().lines() {
            let line = clean(line);
            if line.trim().is_empty() {
                writeln!(out)?;
            } else {
                writeln!(out, "{indent}{}", line.trim_end())?;
            }
        }
    }
    Ok(())
}

/// Drops control characters so stored text can never send escape codes to
/// the terminal.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(store: &Store, limit: Option<usize>, project: Option<&str>) -> String {
        let project = project.map(|name| store.project_by_name(name).unwrap().unwrap());
        let mut out = Vec::new();
        print_list(store, limit, project.as_ref(), &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    /// Two projects. Created in this order: Renew passport (Home), Call the
    /// plumber (Home), Send the invoice (Work), Buy milk (Home).
    fn sample() -> Store {
        let store = Store::open_in_memory().unwrap();
        let home = store.create_project("Home").unwrap();
        let work = store.create_project("Work").unwrap();
        store.insert(home, "Renew passport", "").unwrap();
        store
            .insert(home, "Call the plumber", "Kitchen sink is leaking again.")
            .unwrap();
        store.insert(work, "Send the invoice", "Net 30.").unwrap();
        store
            .insert(
                home,
                "Buy milk",
                "Two liters, the organic kind.\n\nAlso check the oat milk price.\n",
            )
            .unwrap();
        store
    }

    #[test]
    fn without_a_project_lists_the_latest_tasks_of_all_projects() {
        assert_eq!(
            listing(&sample(), Some(5), None),
            "1. Home - Buy milk\n   Two liters, the organic kind.\n\n   \
             Also check the oat milk price.\n\
             2. Work - Send the invoice\n   Net 30.\n\
             3. Home - Call the plumber\n   Kitchen sink is leaking again.\n\
             4. Home - Renew passport\n"
        );
    }

    #[test]
    fn with_a_project_lists_only_its_tasks_without_the_name() {
        assert_eq!(
            listing(&sample(), Some(5), Some("Home")),
            "1. Renew passport\n\
             2. Call the plumber\n   Kitchen sink is leaking again.\n\
             3. Buy milk\n   Two liters, the organic kind.\n\n   \
             Also check the oat milk price.\n"
        );
        assert_eq!(
            listing(&sample(), None, Some("work")),
            "1. Send the invoice\n   Net 30.\n"
        );
    }

    #[test]
    fn limit_caps_the_count() {
        assert_eq!(
            listing(&sample(), Some(2), None),
            "1. Home - Buy milk\n   Two liters, the organic kind.\n\n   \
             Also check the oat milk price.\n\
             2. Work - Send the invoice\n   Net 30.\n"
        );
        assert_eq!(
            listing(&sample(), Some(1), Some("Home")),
            "1. Renew passport\n"
        );
        assert_eq!(listing(&sample(), Some(0), None), "");
        assert_eq!(listing(&sample(), Some(0), Some("Home")), "");
    }

    #[test]
    fn no_limit_lists_everything() {
        assert_eq!(listing(&sample(), None, None).matches(". ").count(), 4);
        assert_eq!(
            listing(&sample(), None, Some("Home")).matches(". ").count(),
            3
        );
    }

    #[test]
    fn a_project_is_listed_in_its_manual_order_the_rest_by_creation() {
        let store = Store::open_in_memory().unwrap();
        let work = store.create_project("Work").unwrap();
        let a = store.insert(work, "a", "").unwrap();
        let b = store.insert(work, "b", "").unwrap();
        let c = store.insert(work, "c", "").unwrap();
        let d = store.insert(work, "d", "").unwrap();
        store.save_order(&[b, d, a, c]).unwrap();
        store.set_done(d).unwrap();
        // Main order, completed tasks left out.
        assert_eq!(listing(&store, None, Some("Work")), "1. b\n2. a\n3. c\n");
        // Newest first, whatever the manual order is.
        assert_eq!(
            listing(&store, None, None),
            "1. Work - c\n2. Work - b\n3. Work - a\n"
        );
    }

    #[test]
    fn empty_lists_say_so() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(listing(&store, Some(5), None), "No open tasks.\n");
        assert_eq!(listing(&store, None, None), "No open tasks.\n");

        let work = store.create_project("Work").unwrap();
        store.create_project("Home").unwrap();
        let only = store.insert(work, "a", "").unwrap();
        assert_eq!(
            listing(&store, Some(5), Some("Home")),
            "No open tasks in Home.\n"
        );
        store.set_done(only).unwrap();
        assert_eq!(listing(&store, None, None), "No open tasks.\n");
        assert_eq!(
            listing(&store, None, Some("Work")),
            "No open tasks in Work.\n"
        );
    }

    #[test]
    fn numbers_are_right_aligned_past_nine() {
        let store = Store::open_in_memory().unwrap();
        let work = store.create_project("Work").unwrap();
        for n in 1..=10 {
            store.insert(work, &format!("task {n}"), "note").unwrap();
        }
        let text = listing(&store, None, Some("Work"));
        assert!(text.starts_with(" 1. task 1\n    note\n"));
        assert!(text.ends_with("10. task 10\n    note\n"));
        let text = listing(&store, None, None);
        assert!(text.starts_with(" 1. Work - task 10\n    note\n"));
    }

    #[test]
    fn output_has_no_escape_codes() {
        let store = Store::open_in_memory().unwrap();
        let project = store.create_project("pro\u{1b}[1mject").unwrap();
        store
            .insert(project, "red\u{1b}[31m", "bell\u{7}\nnext")
            .unwrap();
        assert_eq!(
            listing(&store, None, None),
            "1. pro[1mject - red[31m\n   bell\n   next\n"
        );
        store.set_done(1).unwrap();
        let project = store.list_projects().unwrap().remove(0);
        let mut out = Vec::new();
        print_list(&store, None, Some(&project), &mut out).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "No open tasks in pro[1mject.\n"
        );
    }
}
