# scrnshrt

A fast, zero-dependency Rust command-line utility for finding, copying, opening, picking, and cleaning up screenshots on macOS, Windows, and Linux.

`scrnshrt` also makes it easy to include screenshots in coding-agent conversations: copy a screenshot path and paste it into Claude Code, Codex, GitHub Copilot, Antigravity, or your shell workflow. Interactive mode lets you choose one or more screenshots first.

---

## Features

- **Zero Rust dependencies** — uses the Rust standard library and native desktop utilities.
- **macOS detection** — respects `com.apple.screencapture` settings and recognizes screenshot metadata, including localized or renamed files.
- **Windows detection** — defaults to `%USERPROFILE%\OneDrive\Pictures\Screenshots`; set `SCRNSHRT_DIR` to use another folder.
- **Linux detection** — uses the XDG Pictures directory, preferring its `Screenshots` subdirectory when present; set `SCRNSHRT_DIR` to use another folder.
- **Clipboard and pipelines** — copies the selected absolute path or paths to the clipboard and prints them to `stdout`, making them easy to paste into an agent prompt or pass to another command.
- **Interactive picker (`-i`)** — offers a Vim-style multi-select picker on macOS and a numbered console picker on Windows and Linux; all can open or remove screenshots.
- **Safe deletion** — moves files to the macOS Trash, Windows Recycle Bin, or Linux Trash instead of permanently deleting them.

---

## Requirements

- **macOS**, **Windows 10+**, or **Linux**
- **Rust toolchain** (edition 2021) to build from source
- On macOS, terminal permission to access your screenshot folder (by default `~/Desktop`) under **System Settings → Privacy & Security → Files and Folders** (or **Full Disk Access**)
- On Windows, PowerShell for clipboard, open, and Recycle Bin operations (included with Windows)
- On Linux, `gio` for Trash operations and `xdg-open` for opening screenshots; clipboard copying uses `wl-copy`, `xclip`, `xsel`, or (under WSL) `clip.exe`

---

## Installation

Clone the repository and build a release binary:

```sh
git clone https://github.com/alvas/scrnshrt.git
cd scrnshrt
cargo build --release
```

On macOS, install `scrnshrt` onto your `PATH` (for example, `~/.cargo/bin`):

```sh
ln -s "$(pwd)/target/release/scrnshrt" ~/.cargo/bin/scrnshrt
```

On Windows, install it with Cargo:

```powershell
cargo install --path .
```

On Linux, install it with Cargo (the binary is placed in `~/.cargo/bin`):

```sh
cargo install --path .
```

### Optional short command (`ss`)

On macOS, if you want a shorter command that also works in **non-interactive shells** (such as Yazi's `:` prompt, shell scripts, or editor commands where `.zshrc` aliases aren't loaded), create a symlink next to `scrnshrt`:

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
| *(none)* | Find the latest screenshot, copy its absolute path to the clipboard, and print it to `stdout` |
| `-o`, `--open` | Same as above, and also open the screenshot in the default image viewer |
| `-i`, `--interactive` | Open the interactive picker (pipeline-friendly) |
| `-c`, `--clean` | Move all detected screenshot files to the Trash / Recycle Bin and print their paths |
| `-d`, `--dir` | Print the configured screenshot directory path |
| `-h`, `--help` | Show help information |
| `-V`, `--version` | Show version information |

> **Note:** `-o`/`--open`, `-i`/`--interactive`, `-c`/`--clean`, and `-d`/`--dir` are mutually exclusive.

### Examples

```sh
# Copy the latest screenshot path and print it
scrnshrt

# Copy the latest screenshot path and open it in the default image viewer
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

On macOS, interactive mode renders to `/dev/tty` inside an alternate screen buffer. On Windows, it uses `fzf` for a full-screen fuzzy picker when `fzf` is installed; otherwise, it falls back to the numbered console picker. Windows and Linux numbered pickers can open or move selected screenshots to Trash. In all modes, only the final selected path or paths are written to `stdout`, so the command can be used in pipelines.

### macOS Keybindings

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

### Windows Picker

When `fzf` is available on `PATH`, the Windows picker supports fuzzy search, multi-select, and these actions:

| Key | Action |
| --- | --- |
| `j` / `k` | Move down / up |
| `Space` / `Tab` | Toggle selection and move down |
| `Enter` | Copy selected paths (or the current item) to the clipboard and `stdout` |
| `v` | Open the selected screenshot |
| `d` | Move selected screenshots to the Recycle Bin |
| `q` / `Esc` | Cancel |

Without `fzf`, the numbered console picker remains available. `yazi` is a full-screen file manager; `fzf` is used here as the focused picker.

### Output Format

In the macOS picker, pressing `Enter` wraps each selected path in double quotes (escaping `\` and `"`) and joins them with `, ` in selection order:

```text
"/Users/you/Desktop/Screenshot 2026-12-18 at 6.32.10 PM.png", "/Users/you/Desktop/Screenshot 2026-12-18 at 6.16.39 PM.png"
```

On Windows, enter numbers such as `1,3` to copy selections, `v 2` to open a screenshot, `d 1,3` to move selections to the Recycle Bin, or `q` to quit. Press Enter without a selection to choose the newest screenshot.

When multiple screenshots are selected in the macOS picker, the most recently selected item is marked with `[*]` (others with `[x]`) so you can immediately tell which file `v` will open.

---

## How Screenshots Are Detected

On macOS, `scrnshrt` reads `com.apple.screencapture` via `/usr/bin/defaults`:

- **`location`** — screenshot directory (defaults to `~/Desktop`; supports `~` expansion)
- **`name`** — custom screenshot filename prefix (checked in addition to `"Screenshot "` and `"Screen Shot "`)
- **`type`** — custom file extension (checked in addition to `png`, `jpg`, `jpeg`, `tiff`, `tif`, `heic`, `pdf`, `gif`, `bmp`)

Any non-hidden file with a supported extension is treated as a screenshot if its name matches one of the prefixes or it carries the `com.apple.metadata:kMDItemIsScreenCapture` extended attribute. Renamed screenshots remain detectable when that metadata is preserved. Results are sorted newest first by modification time (falling back to creation time, then filename).

On Windows, the default directory is `%USERPROFILE%\OneDrive\Pictures\Screenshots`. Any non-hidden file with a supported extension in that directory is included, so renaming it does not hide it. Set `SCRNSHRT_DIR` if Windows saves screenshots in another location.

On Linux, the default directory is the XDG Pictures directory (from `xdg-user-dir PICTURES`, or `~/Pictures` as a fallback). If that location contains a `Screenshots` subdirectory, it is used instead. Any non-hidden file with a supported extension in the selected directory is included, so renaming it does not hide it. Set `SCRNSHRT_DIR` to use another location.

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
    └── main.rs   # CLI parsing, screenshot discovery, platform integrations, and interactive picker
```

## License

This project is licensed under the [MIT License](LICENSE).
