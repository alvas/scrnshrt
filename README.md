# scrnshrt

A fast, zero-dependency macOS command-line utility written in Rust for finding, copying, opening, picking, and cleaning up screenshots.

It automatically respects your macOS `com.apple.screencapture` configuration, handles localized or renamed screenshot files via extended attributes, preserves UTF-8 filenames (such as macOS's narrow no-break space `U+202F`) on the pasteboard, and includes an interactive `fzf`-style picker rendered over `/dev/tty`.

---

## Features

- **Zero external dependencies** — built purely with the Rust standard library and native macOS system tools (`defaults`, `pbcopy`, `open`, `trash`) and syscalls (`getxattr`, `termios`, `ioctl`, `poll`).
- **System-aware detection** — reads `location`, `name`, and `type` from `com.apple.screencapture`, checks both filename prefixes and the `com.apple.metadata:kMDItemIsScreenCapture` extended attribute, skips hidden files, and sorts newest first.
- **Unicode-safe clipboard** — ensures `LC_CTYPE=UTF-8` is passed to `pbcopy` when no locale variable is set, avoiding corrupted paths containing non-ASCII spaces or characters.
- **Interactive picker (`-i`)** — Vim-style navigation, multi-select with selection-order tracking, quick preview, Trash cleanup, and `/dev/tty` rendering so it composes cleanly in shell pipelines.
- **Safe deletion** — moves files to the macOS Trash (`/usr/bin/trash -s`) instead of permanently deleting them.

---

## Requirements

- **macOS** (uses macOS-specific screenshot metadata and system binaries)
- **Rust toolchain** (edition 2021) to build from source
- Terminal permission to access your screenshot folder (by default `~/Desktop`) under **System Settings → Privacy & Security → Files and Folders** (or **Full Disk Access**)

---

## Installation

Clone the repository and build a release binary:

```sh
git clone https://github.com/alvas/scrnshrt.git
cd scrnshrt
cargo build --release
```

Install `scrnshrt` onto your `PATH` (for example, `~/.cargo/bin`):

```sh
ln -s "$(pwd)/target/release/scrnshrt" ~/.cargo/bin/scrnshrt
```

### Optional short command (`ss`)

If you want a shorter command that also works in **non-interactive shells** (such as Yazi's `:` prompt, shell scripts, or editor commands where `.zshrc` aliases aren't loaded), create a symlink next to `scrnshrt`:

```sh
ln -s scrnshrt ~/.cargo/bin/ss
```

---

## Usage

```text
scrnshrt [OPTIONS]
```

| Flag | Description |
| --- | --- |
| *(none)* | Find the latest screenshot, copy its absolute path to the pasteboard, and print it to `stdout` |
| `-o`, `--open` | Same as above, and also open the screenshot in Preview for markup |
| `-i`, `--interactive` | Open the interactive picker over `/dev/tty` (pipeline-friendly) |
| `-c`, `--clean` | Move all detected screenshot files to the Trash and print their paths |
| `-d`, `--dir` | Print the configured screenshot directory path |
| `-h`, `--help` | Show help information |
| `-V`, `--version` | Show version information |

> **Note:** `-o`/`--open`, `-i`/`--interactive`, `-c`/`--clean`, and `-d`/`--dir` are mutually exclusive.

### Examples

```sh
# Copy the latest screenshot path and print it
scrnshrt

# Copy the latest screenshot path and open it in Preview
scrnshrt -o

# Pick one or more screenshots interactively and capture the quoted CSV output
selected=$(scrnshrt -i)

# Pipe the interactive output to another command
scrnshrt -i | cat

# Move all screenshots in the configured folder to the Trash
scrnshrt -c

# Print the active screenshot folder
scrnshrt -d
```

---

## Interactive Mode (`-i` / `--interactive`)

Interactive mode renders directly to `/dev/tty` inside an alternate screen buffer and writes final output to `stdout`, allowing it to be used in pipelines just like `fzf`. The terminal state is always restored cleanly on exit.

### Keybindings

| Key | Action |
| --- | --- |
| `j` / `Down` / `Ctrl-N` | Move cursor down |
| `k` / `Up` / `Ctrl-P` | Move cursor up |
| `Ctrl-D` / `PageDown` | Move down half a page |
| `Ctrl-U` / `PageUp` | Move up half a page |
| `gg` / `Home` | Jump to the top of the list |
| `G` / `End` | Jump to the bottom of the list |
| `Space` | Toggle selection on the current item (recording selection order) and advance the cursor |
| `v` | Open the **last-selected** screenshot in Preview (or the highlighted item if nothing is selected) |
| `d` | Move selected screenshots to the Trash (or the highlighted item if nothing is selected) and refresh the list |
| `Enter` | Exit, copy selected absolute paths to the pasteboard, and print them to `stdout` (falls back to the highlighted item if nothing is selected) |
| `q` / `Esc` / `Ctrl-C` | Cancel without modifying the pasteboard or printing to `stdout` (exits with status `130`) |

### Output Format

On `Enter`, each selected path is wrapped in double quotes (escaping `\` and `"`) and joined with `, ` in selection order:

```text
"/Users/you/Desktop/Screenshot 2026-12-18 at 6.32.10 PM.png", "/Users/you/Desktop/Screenshot 2026-12-18 at 6.16.39 PM.png"
```

When multiple screenshots are selected, the most recently selected item is marked with `[*]` (others with `[x]`) so you can immediately tell which file `v` will open.

---

## How Screenshots Are Detected

`scrnshrt` reads `com.apple.screencapture` via `/usr/bin/defaults`:

- **`location`** — screenshot directory (defaults to `~/Desktop`; supports `~` expansion)
- **`name`** — custom screenshot filename prefix (checked in addition to `"Screenshot "` and `"Screen Shot "`)
- **`type`** — custom file extension (checked in addition to `png`, `jpg`, `jpeg`, `tiff`, `tif`, `heic`, `pdf`, `gif`, `bmp`)

Any non-hidden file with a supported extension is treated as a screenshot if **either** its name matches one of the prefixes **or** it carries the `com.apple.metadata:kMDItemIsScreenCapture` extended attribute. Results are sorted newest first by modification time (falling back to creation time, then filename).

---

## Development

Run the unit tests:

```sh
cargo test
```

Build the optimized binary:

```sh
cargo build --release
```

### Project Layout

```text
.
├── Cargo.toml
├── Cargo.lock
├── README.md
└── src
    └── main.rs   # CLI parsing, screenshot discovery, macOS integrations, and interactive TUI
```

## License

This project is licensed under the [MIT License](LICENSE).
