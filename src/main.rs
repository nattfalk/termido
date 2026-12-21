mod app;
mod cli;
mod db;
mod form;
mod ui;

use std::io::{self, IsTerminal};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::Parser;
use directories::ProjectDirs;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use crate::app::App;
use crate::db::Store;

/// A full-screen todo list for the terminal.
///
/// Run without arguments to open the app.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Print the top N open tasks and exit (all of them if N is left out)
    #[arg(short, long, value_name = "N")]
    list: Option<Option<usize>>,

    /// Use this database file instead of the default one
    #[arg(long, value_name = "PATH")]
    db: Option<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let path = match args.db {
        Some(path) => path,
        None => default_db_path()?,
    };
    let store = Store::open(&path)?;

    if let Some(limit) = args.list {
        return match cli::print_list(&store, limit, &mut io::stdout().lock()) {
            // The reader went away (`termido -l | head -1`): not an error.
            Err(error) if is_broken_pipe(&error) => Ok(()),
            result => result,
        };
    }

    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        bail!("termido needs an interactive terminal; use `termido -l` to print tasks");
    }
    let mut app = App::new(store)?;
    let mut terminal = ratatui::try_init().context("cannot set up the terminal")?;
    let result = run(&mut terminal, &mut app);
    ratatui::restore();
    result
}

fn run(terminal: &mut DefaultTerminal, app: &mut App) -> Result<()> {
    while !app.should_quit {
        terminal.draw(|frame| ui::draw(frame, app))?;
        // Blocks until something happens. A resize needs no handling of its
        // own: the next loop iteration redraws at the new size.
        if let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            // A task takes up to two rows; header and footer take two more.
            let height = terminal.size()?.height as usize;
            app.page = (height.saturating_sub(2) / 2).max(1);
            app.handle_key(key);
        }
    }
    Ok(())
}

fn default_db_path() -> Result<PathBuf> {
    let dirs = ProjectDirs::from("", "", "termido")
        .context("cannot find your home directory; pass --db <PATH> instead")?;
    Ok(dirs.data_dir().join("termido.db"))
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}
