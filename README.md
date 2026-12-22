# termido

Terminal based Todo app since I'm tired of all slow and/or mediocre desktop/web applications. Terminal for the win! :D

[![CI](https://github.com/nattfalk/termido/actions/workflows/ci.yml/badge.svg)](https://github.com/nattfalk/termido/actions/workflows/ci.yml)

A full-screen todo list for the terminal, written in Rust. Tasks are grouped
into projects and stored in a local SQLite database.

```text
 termido v0.2.1  Home / Main                                             3 open

 ●  Buy milk
    Two liters, the organic kind if they have it. Also check the oat milk pric…

 ○  Call the plumber
    Kitchen sink is leaking again.

 ○  Renew passport


 New (n)  Details (d)  Done (x)  Remove (r)  Reorder (o)  History (h)
 Switch (p)  Projects (P)  Quit (q)
```

## Install

### Prebuilt binaries

Download the archive for your system from the
[releases page](https://github.com/nattfalk/termido/releases), unpack it, and
move `termido` (`termido.exe` on Windows) to a folder on your `PATH`.

| System               | Archive                                              |
| -------------------- | ---------------------------------------------------- |
| macOS, Apple silicon | `termido-<version>-aarch64-apple-darwin.tar.gz`      |
| macOS, Intel         | `termido-<version>-x86_64-apple-darwin.tar.gz`       |
| Linux, x86-64        | `termido-<version>-x86_64-unknown-linux-musl.tar.gz` |
| Windows, x86-64      | `termido-<version>-x86_64-pc-windows-msvc.zip`       |

`SHA256SUMS` in each release lists the checksums of the archives.

The binaries are not signed. macOS blocks an unsigned program that was
downloaded with a browser; allow it with:

```sh
xattr -d com.apple.quarantine termido
```

### From source

You need [Rust](https://rustup.rs) 1.89 or newer and a C compiler (SQLite is
compiled into the binary).

```sh
cargo install --locked --git https://github.com/nattfalk/termido
```

This builds termido and puts it in `~/.cargo/bin`. To build from a clone
instead:

```sh
git clone https://github.com/nattfalk/termido
cd termido
cargo install --locked --path .
```

## Usage

```sh
termido
```

opens the app. It uses the whole terminal and needs at least 40 columns and
10 rows.

Every task belongs to a project, and the app shows one project at a time. Its
name is in the top row, next to the name of the view:

- **Main** lists the project's open tasks,
- **History** lists its completed tasks,
- **Projects** lists all projects.

The row the cursor is on is marked with `●`, all others with `○`. The bottom
rows always show the commands that are available.

### Projects

The first time termido starts it asks what to call your first project. Press
`Enter` without typing anything to call it `Default`. After that, termido
opens the project you used last.

- `p` opens a list of your projects on top of the tasks. Type a few letters to
  narrow it down, pick one with `Up` / `Down`, and press `Enter` to switch.
- `P` (`Shift+P`) opens the Projects view, where you create, rename and remove
  projects.
- To move a task to another project, edit it and change its **Project** field.
  The task lands at the bottom of the other project.

Removing a project also removes every task in it, open and completed. termido
asks first and says how many tasks that is. The last remaining project cannot
be removed.

A project name can be up to 40 characters, and two projects cannot share a
name (`Work` and `work` count as the same).

### Keys

In Main and History:

| Key                           | Action                                             |
| ----------------------------- | -------------------------------------------------- |
| `Up` / `Down` or `k` / `j`    | Move the cursor                                    |
| `g` / `G` or `Home` / `End`   | Jump to the first / last task                      |
| `PgUp` / `PgDn`               | Move a page                                        |
| `n`                           | New task                                           |
| `d` or `Enter`                | Details of the task under the cursor               |
| `x` or `Space`                | Done: move the task to History (Reopen in History) |
| `r`                           | Remove the task for good, after a y/n confirmation |
| `o`                           | Reorder: move the task up or down                  |
| `h`                           | Switch to History                                  |
| `m`                           | Switch back to Main (shown instead of `h`)         |
| `p`                           | Switch to another project                          |
| `P`                           | Open the Projects view                             |
| `q` or `Ctrl+C`               | Quit                                               |

New and reopened tasks are added at the bottom. To change the order, press `o`,
move the task with `Up` / `Down` (`g` / `G` for top / bottom), then `Enter` to
save or `Esc` to put it back. Each project has its own order.

In the Projects view:

| Key                           | Action                                             |
| ----------------------------- | -------------------------------------------------- |
| `Up` / `Down` or `k` / `j`    | Move the cursor (`g` / `G`, `PgUp` / `PgDn` too)   |
| `n`                           | New project                                        |
| `e`                           | Rename the project under the cursor                |
| `r`                           | Remove the project and its tasks, after a y/n confirmation |
| `Enter`                       | Open the project: show its tasks in Main           |
| `m`                           | Back to Main without switching project             |
| `q` or `Ctrl+C`               | Quit                                               |

In the New and Edit popup:

| Key                 | Action                                               |
| ------------------- | ---------------------------------------------------- |
| `Tab` / `Shift+Tab` | Go to the next / previous field: title, description, project |
| `Enter`             | In the title: go to the description. In the description: new line |
| `Left` / `Right`    | In the project field: choose another project         |
| `Ctrl+S`            | Save                                                 |
| `Esc`               | Cancel (asks first if you changed anything)          |

The project field is only a stop for `Tab` when there is more than one
project.

In the Details popup:

| Key                        | Action                 |
| -------------------------- | ---------------------- |
| `e`                        | Edit the task          |
| `Up` / `Down` or `k` / `j` | Scroll a long description |
| `Esc`                      | Close                  |

### List tasks without opening the app

```sh
termido -l 5
```

prints the five open tasks that were created most recently, whatever project
they are in, and exits. Each title starts with the name of its project:

```text
1. Home - Buy milk
   Two liters, the organic kind if they have it.
   Also check the oat milk price.
2. Work - Send the invoice
   Net 30, attach the timesheet.
3. Home - Call the plumber
   Kitchen sink is leaking again.
```

Add `-p` to list one project only. Its tasks are printed in the same order as
in its Main view, and without the project name:

```sh
termido -l 5 -p Home
```

```text
1. Buy milk
   Two liters, the organic kind if they have it.
   Also check the oat milk price.
2. Call the plumber
   Kitchen sink is leaking again.
3. Renew passport
```

Leave out the number (`termido -l`) to print all open tasks. The output is
plain text, so it works in scripts and pipes.

### Options

| Option                   | Meaning                                                      |
| ------------------------ | ------------------------------------------------------------ |
| `-l`, `--list [N]`       | Print `N` open tasks and exit (all if `N` is left out)       |
| `-p`, `--project <NAME>` | With `-l`: list only this project. Without: open the app in it |
| `--db <PATH>`            | Use this database file instead of the default one            |
| `-h`, `--help`           | Show help                                                    |
| `-V`, `--version`        | Show the version                                             |

The project name is matched without regard to case. A name that does not
exist is an error, and the message lists the projects that do.

### Where tasks are stored

All projects and tasks are in one SQLite file per user, created on first start:

| System  | Path                                                |
| ------- | --------------------------------------------------- |
| macOS   | `~/Library/Application Support/termido/termido.db`  |
| Linux   | `~/.local/share/termido/termido.db` (or under `$XDG_DATA_HOME`) |
| Windows | `%APPDATA%\termido\data\termido.db`                 |

To keep a completely separate set of projects and tasks, point termido at
another file with `--db`:

```sh
termido --db ./tasks.db
```

## Development

```sh
cargo run                      # start the app
cargo test                     # run the tests
cargo fmt --check              # check formatting
cargo clippy --all-targets -- -D warnings
```

Every push and pull request runs these checks on GitHub Actions, runs the
tests on Linux, macOS and Windows, and builds the release binaries for all
four targets ([ci.yml](.github/workflows/ci.yml)). A change that touches only
Markdown files, such as this README, starts no run.

## Versioning and releases

termido follows [Semantic Versioning](https://semver.org). The version in
`Cargo.toml` is the single source of truth: `termido --version` prints it, and
a release is the git tag `v` + that version, for example `v0.2.0`.

What the version number makes promises about:

- the command-line options and the format of the `-l` output,
- the keys,
- the database file.

| Change                                                              | Bump    |
| ------------------------------------------------------------------- | ------- |
| Bug fix, no change in behaviour that someone could rely on          | Patch   |
| New feature, option or key; everything that worked still works      | Minor   |
| Removed or changed option, output format or key                     | Major   |

While the version is `0.x`, a minor bump may also contain a breaking change.

The database is treated more strictly than the rest: a newer termido always
opens a database made by an older one and upgrades it in place. Going back is
not supported; an older termido refuses a database that a newer one has
upgraded.

Version 0.2.0 added projects. The first time it opens a database from 0.1.0,
it puts all existing tasks, in their order, in a project called `Default`.

To publish a release:

1. Set the new version in `Cargo.toml` and run `cargo check` so that
   `Cargo.lock` follows.
2. Commit and tag it, then push both:

   ```sh
   git commit -am "Release v0.2.0"
   git tag -a v0.2.0 -m "termido v0.2.0"
   git push origin main v0.2.0
   ```

The tag starts [release.yml](.github/workflows/release.yml). It stops if the
tag does not match `Cargo.toml` or is not on `main`, runs the full CI, and
then publishes a GitHub release with the binaries, their checksums and
generated release notes. A tag with a suffix, such as `v0.3.0-rc.1`, is
published as a pre-release.

GitHub sometimes has no macOS runner free and cancels the macOS job after 15
minutes, which fails the run. Nothing is wrong with the release then: re-run
the failed jobs of that run and it continues from there. The tag stays as it
is.

## License

[MIT](LICENSE)
