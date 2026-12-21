# termido

Terminal based Todo app

[![CI](https://github.com/nattfalk/termido/actions/workflows/ci.yml/badge.svg)](https://github.com/nattfalk/termido/actions/workflows/ci.yml)

A full-screen todo list for the terminal, written in Rust. Tasks are stored in
a local SQLite database.

```text
 termido  Main                                                           3 open
 ●  Buy milk
    Two liters, the organic kind if they have it. Also check the oat milk pric…
 ○  Call the plumber
    Kitchen sink is leaking again.
 ○  Renew passport


 New (n)  Details (d)  Done (x)  Remove (r)  Reorder (o)  History (h)  Quit (q)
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

There are two views. **Main** lists the open tasks, **History** the completed
ones. The row the cursor is on is marked with `●`, all others with `○`. The
bottom row always shows the commands that are available.

### Keys

In the list:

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
| `q` or `Ctrl+C`               | Quit                                               |

New tasks are added at the top. To change the order, press `o`, move the task
with `Up` / `Down` (`g` / `G` for top / bottom), then `Enter` to save or `Esc`
to put it back.

In the New and Edit popup:

| Key                 | Action                                               |
| ------------------- | ---------------------------------------------------- |
| `Tab` / `Shift+Tab` | Switch between title and description                 |
| `Enter`             | In the title: go to the description. In the description: new line |
| `Ctrl+S`            | Save                                                 |
| `Esc`               | Cancel (asks first if you changed anything)          |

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

prints the top five open tasks, in the same order as the Main view, and exits:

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

| Option             | Meaning                                                      |
| ------------------ | ------------------------------------------------------------ |
| `-l`, `--list [N]` | Print the top `N` open tasks and exit (all if `N` is left out) |
| `--db <PATH>`      | Use this database file instead of the default one            |
| `-h`, `--help`     | Show help                                                    |
| `-V`, `--version`  | Show the version                                             |

### Where tasks are stored

All tasks are in one SQLite file per user, created on first start:

| System  | Path                                                |
| ------- | --------------------------------------------------- |
| macOS   | `~/Library/Application Support/termido/termido.db`  |
| Linux   | `~/.local/share/termido/termido.db` (or under `$XDG_DATA_HOME`) |
| Windows | `%APPDATA%\termido\data\termido.db`                 |

To keep a separate list, for example one per project, point termido at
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
four targets ([ci.yml](.github/workflows/ci.yml)).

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

## License

[MIT](LICENSE)
