//! Plain-text output for `termido -l`, printed without opening the app.

use std::io::Write;

use anyhow::Result;

use crate::db::Store;

/// Prints the top `limit` open tasks (all of them when `limit` is `None`) as
/// a numbered list, in the same order as the Main view.
pub fn print_list(store: &Store, limit: Option<usize>, out: &mut impl Write) -> Result<()> {
    let tasks = store.list_open()?;
    if tasks.is_empty() {
        writeln!(out, "No open tasks.")?;
        return Ok(());
    }

    let shown = &tasks[..limit.unwrap_or(tasks.len()).min(tasks.len())];
    // Right-align the numbers so titles line up past nine tasks.
    let number_width = shown.len().to_string().len();
    let indent = " ".repeat(number_width + 2);
    for (index, task) in shown.iter().enumerate() {
        writeln!(out, "{:>number_width$}. {}", index + 1, clean(&task.title))?;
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
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(store: &Store, limit: Option<usize>) -> String {
        let mut out = Vec::new();
        print_list(store, limit, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn sample() -> Store {
        let store = Store::open_in_memory().unwrap();
        store.insert("Renew passport", "").unwrap();
        store
            .insert("Call the plumber", "Kitchen sink is leaking again.")
            .unwrap();
        store
            .insert(
                "Buy milk",
                "Two liters, the organic kind.\n\nAlso check the oat milk price.\n",
            )
            .unwrap();
        store
    }

    #[test]
    fn numbered_list_with_indented_descriptions() {
        assert_eq!(
            listing(&sample(), Some(5)),
            "1. Buy milk\n   Two liters, the organic kind.\n\n   Also check the oat milk price.\n\
             2. Call the plumber\n   Kitchen sink is leaking again.\n\
             3. Renew passport\n"
        );
    }

    #[test]
    fn limit_caps_the_count() {
        assert_eq!(
            listing(&sample(), Some(2)),
            "1. Buy milk\n   Two liters, the organic kind.\n\n   Also check the oat milk price.\n\
             2. Call the plumber\n   Kitchen sink is leaking again.\n"
        );
        assert_eq!(listing(&sample(), Some(0)), "");
    }

    #[test]
    fn no_limit_lists_everything() {
        assert_eq!(listing(&sample(), None).matches(". ").count(), 3);
    }

    #[test]
    fn follows_the_manual_order_and_skips_done_tasks() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert("a", "").unwrap();
        let b = store.insert("b", "").unwrap();
        let c = store.insert("c", "").unwrap();
        store.save_order(&[a, c, b]).unwrap();
        store.set_done(c).unwrap();
        assert_eq!(listing(&store, None), "1. a\n2. b\n");
    }

    #[test]
    fn empty_list_says_so() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(listing(&store, Some(5)), "No open tasks.\n");
        assert_eq!(listing(&store, None), "No open tasks.\n");
    }

    #[test]
    fn numbers_are_right_aligned_past_nine() {
        let store = Store::open_in_memory().unwrap();
        for n in (1..=10).rev() {
            store.insert(&format!("task {n}"), "note").unwrap();
        }
        let text = listing(&store, None);
        assert!(text.starts_with(" 1. task 1\n    note\n"));
        assert!(text.ends_with("10. task 10\n    note\n"));
    }

    #[test]
    fn output_has_no_escape_codes() {
        let store = Store::open_in_memory().unwrap();
        store.insert("red\u{1b}[31m", "bell\u{7}\nnext").unwrap();
        let text = listing(&store, None);
        assert_eq!(text, "1. red[31m\n   bell\n   next\n");
    }
}
