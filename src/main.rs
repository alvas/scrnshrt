use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
#[cfg(target_os = "windows")]
use std::process::Output;
use std::process::{Command, Stdio};
use std::time::SystemTime;

const DEFAULT_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "tiff", "tif", "heic", "pdf", "gif", "bmp",
];
const DEFAULT_PREFIXES: &[&str] = &["Screenshot ", "Screenshot (", "Screenshot_", "Screen Shot "];
#[cfg(target_os = "macos")]
const SCREENSHOT_XATTR: &str = "com.apple.metadata:kMDItemIsScreenCapture";

#[derive(Debug, PartialEq, Eq)]
struct CliOptions {
    open: bool,
    clean: bool,
    print_dir: bool,
    interactive: bool,
    show_help: bool,
    show_version: bool,
}

#[derive(Debug, Clone)]
struct ScreencaptureConfig {
    location: PathBuf,
    custom_name: Option<String>,
    custom_type: Option<String>,
}

#[derive(Debug)]
struct Candidate {
    path: PathBuf,
    timestamp: SystemTime,
    file_name: String,
}

fn parse_args<I, S>(args: I) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut opts = CliOptions {
        open: false,
        clean: false,
        print_dir: false,
        interactive: false,
        show_help: false,
        show_version: false,
    };

    for arg in args {
        match arg.as_ref() {
            "-o" | "--open" => opts.open = true,
            "-c" | "--clean" => opts.clean = true,
            "-d" | "--dir" => opts.print_dir = true,
            "-i" | "--interactive" => opts.interactive = true,
            "-h" | "--help" => opts.show_help = true,
            "-V" | "--version" => opts.show_version = true,
            other => {
                return Err(format!(
                    "Unknown option: {other}\nTry 'scrnshrt --help' for usage."
                ));
            }
        }
    }

    let action_count =
        opts.open as u8 + opts.clean as u8 + opts.print_dir as u8 + opts.interactive as u8;
    if action_count > 1 {
        return Err(
            "Options '-o'/'--open', '-c'/'--clean', '-d'/'--dir', and '-i'/'--interactive' cannot be combined."
                .to_string(),
        );
    }

    Ok(opts)
}

fn print_help() {
    println!(
        "\
scrnshrt {}
Find the latest screenshot, copy its absolute path to the clipboard,
and optionally open it in your default image viewer.

USAGE:
    scrnshrt [OPTIONS]

OPTIONS:
    -o, --open          Open the latest screenshot in your default image viewer
    -i, --interactive   Interactively pick, view, or remove screenshots
    -c, --clean         Move all existing screenshot files to Trash / Recycle Bin
    -d, --dir           Print the screenshot folder path
    -h, --help          Print this help message
    -V, --version       Print version information",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(target_os = "macos")]
fn read_default_key(key: &str) -> Option<String> {
    let output = Command::new("/usr/bin/defaults")
        .args(["read", "com.apple.screencapture", key])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let raw = String::from_utf8(output.stdout).ok()?;
    let trimmed = raw.trim_end_matches(&['\n', '\r'][..]);
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(target_os = "macos")]
fn expand_tilde(raw: &str, home: Option<&Path>) -> PathBuf {
    if raw == "~" {
        if let Some(h) = home {
            return h.to_path_buf();
        }
    } else if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(h) = home {
            return h.join(rest);
        }
    }
    PathBuf::from(raw)
}

#[cfg(target_os = "macos")]
fn load_config() -> Result<ScreencaptureConfig, String> {
    let home = env::var_os("HOME").map(PathBuf::from);
    let location = match read_default_key("location") {
        Some(raw) => expand_tilde(&raw, home.as_deref()),
        None => home
            .ok_or_else(|| "Could not determine HOME directory to locate Desktop.".to_string())?
            .join("Desktop"),
    };

    let custom_name = read_default_key("name");
    let custom_type =
        read_default_key("type").map(|t| t.trim_start_matches('.').to_ascii_lowercase());

    Ok(ScreencaptureConfig {
        location,
        custom_name,
        custom_type,
    })
}

#[cfg(target_os = "windows")]
fn load_config() -> Result<ScreencaptureConfig, String> {
    let home = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| "Could not determine the user profile directory.".to_string())?;
    let location =
        windows_screenshot_directory(&home, env::var_os("SCRNSHRT_DIR").map(PathBuf::from));

    Ok(ScreencaptureConfig {
        location,
        custom_name: None,
        custom_type: None,
    })
}

#[cfg(target_os = "linux")]
fn load_config() -> Result<ScreencaptureConfig, String> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "Could not determine HOME directory.".to_string())?;
    let pictures = env::var_os("XDG_PICTURES_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            let output = Command::new("xdg-user-dir").arg("PICTURES").output().ok()?;
            if !output.status.success() {
                return None;
            }
            let path = String::from_utf8(output.stdout).ok()?;
            let path = path.trim();
            (!path.is_empty()).then(|| PathBuf::from(path))
        })
        .unwrap_or_else(|| home.join("Pictures"));
    let location =
        linux_screenshot_directory(&pictures, env::var_os("SCRNSHRT_DIR").map(PathBuf::from));

    Ok(ScreencaptureConfig {
        location,
        custom_name: None,
        custom_type: None,
    })
}

#[cfg(target_os = "linux")]
fn linux_screenshot_directory(pictures: &Path, override_dir: Option<PathBuf>) -> PathBuf {
    override_dir.unwrap_or_else(|| {
        let screenshots = pictures.join("Screenshots");
        if screenshots.is_dir() {
            screenshots
        } else {
            pictures.to_path_buf()
        }
    })
}

#[cfg(any(target_os = "windows", test))]
fn windows_screenshot_directory(home: &Path, override_dir: Option<PathBuf>) -> PathBuf {
    override_dir.unwrap_or_else(|| home.join("OneDrive").join("Pictures").join("Screenshots"))
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn load_config() -> Result<ScreencaptureConfig, String> {
    Err("scrnshrt currently supports macOS, Windows, and Linux.".to_string())
}

fn has_supported_extension(path: &Path, custom_type: Option<&str>) -> bool {
    let Some(ext) = path.extension().and_then(OsStr::to_str) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    if let Some(ct) = custom_type {
        if !ct.is_empty() && lower == ct {
            return true;
        }
    }
    DEFAULT_EXTENSIONS.contains(&lower.as_str())
}

fn matches_screenshot_name(file_name: &str, custom_name: Option<&str>) -> bool {
    if let Some(prefix) = custom_name {
        if !prefix.is_empty() && starts_with_ignore_ascii_case(file_name, prefix) {
            return true;
        }
    }
    DEFAULT_PREFIXES
        .iter()
        .any(|prefix| starts_with_ignore_ascii_case(file_name, prefix))
}

fn starts_with_ignore_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn is_screenshot_candidate<F>(
    file_name: &str,
    path: &Path,
    custom_name: Option<&str>,
    include_unmarked_images: bool,
    xattr_check: &F,
) -> bool
where
    F: Fn(&Path) -> bool,
{
    include_unmarked_images || matches_screenshot_name(file_name, custom_name) || xattr_check(path)
}

#[cfg(target_os = "macos")]
fn has_screenshot_xattr(path: &Path) -> bool {
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::ptr;

    extern "C" {
        fn getxattr(
            path: *const c_char,
            name: *const c_char,
            value: *mut c_void,
            size: usize,
            position: u32,
            options: c_int,
        ) -> isize;
    }

    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let Ok(c_name) = CString::new(SCREENSHOT_XATTR) else {
        return false;
    };

    // Query attribute size without allocating a buffer.
    let size = unsafe { getxattr(c_path.as_ptr(), c_name.as_ptr(), ptr::null_mut(), 0, 0, 0) };
    size > 0
}

#[cfg(not(target_os = "macos"))]
fn has_screenshot_xattr(_path: &Path) -> bool {
    false
}

fn find_screenshots<F>(config: &ScreencaptureConfig, xattr_check: F) -> Result<Vec<PathBuf>, String>
where
    F: Fn(&Path) -> bool,
{
    let entries = fs::read_dir(&config.location).map_err(|err| {
        if err.kind() == io::ErrorKind::PermissionDenied {
            #[cfg(target_os = "macos")]
            {
                format!(
                    "Permission denied reading '{}'.\n\
                     Grant your terminal access in System Settings > Privacy & Security > Files and Folders (or Full Disk Access).",
                    config.location.display()
                )
            }
            #[cfg(not(target_os = "macos"))]
            {
                format!("Permission denied reading '{}': {err}", config.location.display())
            }
        } else {
            format!(
                "Failed to read screenshot directory '{}': {err}",
                config.location.display()
            )
        }
    })?;

    let mut matches: Vec<Candidate> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = match entry.file_name().into_string() {
            Ok(name) => name,
            Err(_) => continue,
        };

        if file_name.starts_with('.') {
            continue;
        }

        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }

        if !has_supported_extension(&path, config.custom_type.as_deref()) {
            continue;
        }

        let is_screenshot = is_screenshot_candidate(
            &file_name,
            &path,
            config.custom_name.as_deref(),
            cfg!(any(target_os = "windows", target_os = "linux")),
            &xattr_check,
        );
        if !is_screenshot {
            continue;
        }

        let timestamp = metadata
            .modified()
            .or_else(|_| metadata.created())
            .unwrap_or(SystemTime::UNIX_EPOCH);

        matches.push(Candidate {
            path,
            timestamp,
            file_name,
        });
    }

    matches.sort_by(|a, b| (b.timestamp, &b.file_name).cmp(&(a.timestamp, &a.file_name)));

    Ok(matches
        .into_iter()
        .map(|c| fs::canonicalize(&c.path).unwrap_or(c.path))
        .collect())
}

fn find_latest_screenshot<F>(
    config: &ScreencaptureConfig,
    xattr_check: F,
) -> Result<PathBuf, String>
where
    F: Fn(&Path) -> bool,
{
    find_screenshots(config, xattr_check)?
        .into_iter()
        .next()
        .ok_or_else(|| {
            format!(
                "No screenshot files found in '{}'.",
                config.location.display()
            )
        })
}

#[cfg(target_os = "macos")]
const FINDER_TRASH_SCRIPT: &str = r#"on run argv
    set targetFile to POSIX file (item 1 of argv) as alias
    tell application "Finder" to delete targetFile
end run"#;

#[cfg(target_os = "macos")]
fn finder_trash_command(path: &Path) -> Command {
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-e", FINDER_TRASH_SCRIPT]).arg(path);
    command
}

#[cfg(target_os = "macos")]
fn trash_files(paths: &[PathBuf]) -> Result<(), String> {
    for path in paths {
        let output = finder_trash_command(path)
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| format!("Failed to ask Finder to move screenshot to Trash: {err}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr.trim();
            return if detail.is_empty() {
                Err(format!(
                    "Finder Trash operation exited with status {}",
                    output.status
                ))
            } else {
                Err(format!(
                    "Failed to move '{}' to Trash: {detail}",
                    path.display()
                ))
            };
        }
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn windows_fileio_path(path: &Path) -> PathBuf {
    let Some(path) = path.to_str() else {
        return path.to_path_buf();
    };

    if path
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("\\\\?\\UNC\\"))
    {
        return PathBuf::from(format!("\\\\{}", &path[8..]));
    }

    if let Some(path) = path.strip_prefix("\\\\?\\") {
        let bytes = path.as_bytes();
        if bytes.first().is_some_and(|byte| byte.is_ascii_alphabetic())
            && bytes.get(1) == Some(&b':')
            && bytes
                .get(2)
                .is_some_and(|byte| *byte == b'\\' || *byte == b'/')
        {
            return PathBuf::from(path);
        }
    }

    PathBuf::from(path)
}

#[cfg(target_os = "windows")]
fn trash_files(paths: &[PathBuf]) -> Result<(), String> {
    let script = r#"
$ErrorActionPreference = 'Stop'
try {
    Add-Type -AssemblyName Microsoft.VisualBasic
    [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile(
        $env:SCRNSHRT_PATH,
        [Microsoft.VisualBasic.FileIO.UIOption]::OnlyErrorDialogs,
        [Microsoft.VisualBasic.FileIO.RecycleOption]::SendToRecycleBin
    )
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
"#;

    for path in paths {
        let output = powershell(script)
            .env("SCRNSHRT_PATH", windows_fileio_path(path))
            .output()
            .map_err(|err| {
                format!("Failed to start PowerShell for Recycle Bin operation: {err}")
            })?;

        if !output.status.success() {
            return Err(windows_command_error("Recycle Bin operation", &output));
        }
    }

    Ok(())
}

#[cfg(target_os = "linux")]
fn trash_files(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }

    let output = Command::new("gio")
        .arg("trash")
        .args(paths)
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("Failed to run 'gio trash': {err}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        return if detail.is_empty() {
            Err(format!("gio trash exited with status {}", output.status))
        } else {
            Err(format!("Failed to move screenshots to Trash: {detail}"))
        };
    }

    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn trash_files(_paths: &[PathBuf]) -> Result<(), String> {
    Err("Moving screenshots to Trash is supported only on macOS, Windows, and Linux.".to_string())
}

#[cfg(target_os = "macos")]
fn copy_to_pasteboard(text: &str) -> Result<(), String> {
    let mut cmd = Command::new("/usr/bin/pbcopy");
    cmd.stdin(Stdio::piped()).stderr(Stdio::piped());

    // Ensure macOS pbcopy preserves UTF-8 characters such as U+202F (narrow no-break space).
    if env::var_os("LC_ALL").is_none() && env::var_os("LC_CTYPE").is_none() {
        cmd.env("LC_CTYPE", "UTF-8");
    }

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Failed to start pbcopy: {err}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|err| format!("Failed to write to pbcopy: {err}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|err| format!("Failed waiting for pbcopy: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return if detail.is_empty() {
            Err(format!("pbcopy exited with status {}", output.status))
        } else {
            Err(format!("pbcopy failed: {detail}"))
        };
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn copy_to_pasteboard(text: &str) -> Result<(), String> {
    let script = r#"
$ErrorActionPreference = 'Stop'
try {
    $reader = [System.IO.StreamReader]::new(
        [Console]::OpenStandardInput(),
        [System.Text.Encoding]::UTF8
    )
    Set-Clipboard -Value $reader.ReadToEnd()
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
"#;
    let mut child = powershell(script)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Failed to start PowerShell clipboard command: {err}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|err| format!("Failed to write clipboard text to PowerShell: {err}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|err| format!("Failed waiting for PowerShell clipboard command: {err}"))?;
    if !output.status.success() {
        return Err(windows_command_error("Clipboard command", &output));
    }

    Ok(())
}

#[cfg(target_os = "linux")]
fn copy_to_pasteboard(text: &str) -> Result<(), String> {
    let commands: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
        ("clip.exe", &[]),
    ];
    let mut failures = Vec::new();

    for (program, args) in commands {
        let mut child = match Command::new(program)
            .args(*args)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => {
                failures.push(format!("{program}: {err}"));
                continue;
            }
        };

        if let Some(mut stdin) = child.stdin.take() {
            if let Err(err) = stdin.write_all(text.as_bytes()) {
                let _ = child.kill();
                let _ = child.wait();
                failures.push(format!("{program}: failed to write clipboard text: {err}"));
                continue;
            }
        }

        let output = child
            .wait_with_output()
            .map_err(|err| format!("Failed waiting for {program}: {err}"))?;
        if output.status.success() {
            return Ok(());
        }
        let detail = String::from_utf8_lossy(&output.stderr);
        failures.push(if detail.trim().is_empty() {
            format!("{program} exited with status {}", output.status)
        } else {
            format!("{program}: {}", detail.trim())
        });
    }

    if failures.is_empty() {
        Err("Clipboard support requires wl-copy, xclip, xsel, or clip.exe.".to_string())
    } else {
        Err(format!(
            "Could not copy to the clipboard: {}",
            failures.join("; ")
        ))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn copy_to_pasteboard(_text: &str) -> Result<(), String> {
    Err("Clipboard support is available only on macOS, Windows, and Linux.".to_string())
}

#[cfg(target_os = "macos")]
fn open_in_preview(path: &Path) -> Result<(), String> {
    let output = Command::new("/usr/bin/open")
        .args(["-a", "Preview"])
        .arg(path)
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("Failed to launch Preview: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return if detail.is_empty() {
            Err(format!("open exited with status {}", output.status))
        } else {
            Err(format!("Failed to open '{}': {detail}", path.display()))
        };
    }

    Ok(())
}

#[cfg(target_os = "macos")]
fn open_with_default_app(path: &Path) -> Result<(), String> {
    let output = Command::new("/usr/bin/open")
        .args(["-a", "Preview"])
        .arg(path)
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("Failed to open screenshot in Preview: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return if detail.is_empty() {
            Err(format!("open exited with status {}", output.status))
        } else {
            Err(format!(
                "Failed to open '{}' in Preview: {detail}",
                path.display()
            ))
        };
    }

    let script = r#"tell application "Preview" to activate
delay 0.5
tell application "System Events" to keystroke "a" using {command down, shift down}"#;
    let output = Command::new("/usr/bin/osascript")
        .args(["-e", script])
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("Screenshot opened, but could not enable Preview markup: {err}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Screenshot opened, but could not enable Preview markup: {}",
            detail.trim()
        ));
    }

    Ok(())
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn open_with_default_app(path: &Path) -> Result<(), String> {
    open_in_preview(path)
}

#[cfg(target_os = "windows")]
fn open_in_preview(path: &Path) -> Result<(), String> {
    let script = r#"
$ErrorActionPreference = 'Stop'
try {
    Start-Process -FilePath $env:SCRNSHRT_PATH
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
"#;
    let output = powershell(script)
        .env("SCRNSHRT_PATH", path)
        .output()
        .map_err(|err| format!("Failed to start PowerShell to open screenshot: {err}"))?;
    if !output.status.success() {
        return Err(windows_command_error("Open screenshot", &output));
    }

    Ok(())
}

#[cfg(target_os = "linux")]
fn open_in_preview(path: &Path) -> Result<(), String> {
    let output = Command::new("xdg-open")
        .arg(path)
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("Failed to run xdg-open: {err}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        return if detail.is_empty() {
            Err(format!("xdg-open exited with status {}", output.status))
        } else {
            Err(format!("Failed to open '{}': {detail}", path.display()))
        };
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn open_in_preview(_path: &Path) -> Result<(), String> {
    Err("Opening screenshots is supported only on macOS, Windows, and Linux.".to_string())
}

#[cfg(target_os = "windows")]
fn powershell(script: &str) -> Command {
    let mut command = Command::new("powershell.exe");
    command.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-STA",
        "-Command",
        script,
    ]);
    command
}

#[cfg(target_os = "windows")]
fn windows_command_error(action: &str, output: &Output) -> String {
    let detail = String::from_utf8_lossy(&output.stderr);
    let detail = detail.trim();
    if detail.is_empty() {
        format!("{action} failed with status {}", output.status)
    } else {
        format!("{action} failed: {detail}")
    }
}

fn format_quoted_csv(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| {
            let s = p.to_string_lossy();
            let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{escaped}\"")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", test))]
fn rename_screenshot(state: &mut InteractiveState, path: PathBuf, name: String) {
    let mut file_name = std::ffi::OsString::from(name);
    if let Some(ext) = path.extension() {
        file_name.push(".");
        file_name.push(ext);
    }
    let new_path = path.with_file_name(file_name);
    match fs::rename(&path, &new_path) {
        Ok(()) => {
            state.replace_path(&path, new_path.clone());
            state.status = Some(format!("Renamed to: {}", display_name(&new_path)));
        }
        Err(err) => state.status = Some(format!("Rename failed: {err}")),
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Tab,
    Backspace,
    Char(char),
    Ctrl(char),
    Enter,
    Esc,
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", test))]
#[derive(Debug, PartialEq, Eq)]
enum InteractiveAction {
    None,
    Confirm(Vec<PathBuf>),
    Delete(Vec<PathBuf>),
    Open(PathBuf),
    Rename(PathBuf, String),
    Cancel,
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", test))]
#[derive(Debug)]
struct InteractiveState {
    items: Vec<PathBuf>,
    all_items: Vec<PathBuf>,
    search_query: String,
    search_mode: bool,
    pending_g: bool,
    cursor: usize,
    scroll: usize,
    selected: Vec<PathBuf>,
    status: Option<String>,
    rename_path: Option<PathBuf>,
    rename_name: String,
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", test))]
impl InteractiveState {
    fn new(items: Vec<PathBuf>) -> Self {
        Self {
            all_items: items.clone(),
            items,
            search_query: String::new(),
            search_mode: false,
            pending_g: false,
            cursor: 0,
            scroll: 0,
            selected: Vec::new(),
            status: None,
            rename_path: None,
            rename_name: String::new(),
        }
    }

    fn is_selected(&self, path: &Path) -> bool {
        self.selected.iter().any(|p| p == path)
    }

    fn apply_search(&mut self) {
        let query = self.search_query.to_lowercase();
        self.items = if query.is_empty() {
            self.all_items.clone()
        } else {
            self.all_items
                .iter()
                .filter(|path| {
                    let name = display_name(path).to_lowercase();
                    let mut chars = name.chars();
                    query.chars().all(|needle| chars.any(|ch| ch == needle))
                })
                .cloned()
                .collect()
        };
        self.cursor = 0;
        self.scroll = 0;
    }

    fn set_search_mode(&mut self, enabled: bool) {
        self.search_mode = enabled;
    }

    fn move_cursor(&mut self, delta: isize) {
        if self.items.is_empty() {
            self.cursor = 0;
            return;
        }
        let max_idx = (self.items.len() - 1) as isize;
        let next = (self.cursor as isize + delta).clamp(0, max_idx);
        self.cursor = next as usize;
    }

    fn ensure_visible(&mut self, list_height: usize) {
        let height = list_height.max(1);
        if self.items.is_empty() {
            self.cursor = 0;
            self.scroll = 0;
            return;
        }
        if self.cursor >= self.items.len() {
            self.cursor = self.items.len() - 1;
        }
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        } else if self.cursor >= self.scroll + height {
            self.scroll = self.cursor + 1 - height;
        }
        let max_scroll = self.items.len().saturating_sub(height);
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
    }

    fn toggle_current(&mut self) {
        let Some(current) = self.items.get(self.cursor).cloned() else {
            return;
        };
        if let Some(pos) = self.selected.iter().position(|p| p == &current) {
            self.selected.remove(pos);
        } else {
            self.selected.push(current);
        }
        self.move_cursor(1);
    }

    fn action_targets(&self) -> Vec<PathBuf> {
        if !self.selected.is_empty() {
            self.selected.clone()
        } else if let Some(current) = self.items.get(self.cursor) {
            vec![current.clone()]
        } else {
            Vec::new()
        }
    }

    fn view_target(&self) -> Option<PathBuf> {
        self.selected
            .last()
            .cloned()
            .or_else(|| self.items.get(self.cursor).cloned())
    }

    fn remove_paths(&mut self, removed: &[PathBuf]) {
        self.all_items.retain(|p| !removed.iter().any(|r| r == p));
        self.items.retain(|p| !removed.iter().any(|r| r == p));
        self.selected.retain(|p| !removed.iter().any(|r| r == p));
        if self.items.is_empty() {
            self.cursor = 0;
            self.scroll = 0;
        } else if self.cursor >= self.items.len() {
            self.cursor = self.items.len() - 1;
        }
    }

    fn replace_path(&mut self, old: &Path, new: PathBuf) {
        for path in &mut self.all_items {
            if path == old {
                *path = new.clone();
            }
        }
        for path in &mut self.items {
            if path == old {
                *path = new.clone();
            }
        }
        for path in &mut self.selected {
            if path == old {
                *path = new.clone();
            }
        }
    }

    fn handle_key(&mut self, key: Key, list_height: usize) -> InteractiveAction {
        if let Some(path) = self.rename_path.clone() {
            return match key {
                Key::Esc => {
                    self.rename_path = None;
                    self.rename_name.clear();
                    InteractiveAction::None
                }
                Key::Enter => {
                    self.rename_path = None;
                    let name = std::mem::take(&mut self.rename_name);
                    if name.is_empty() {
                        InteractiveAction::None
                    } else {
                        InteractiveAction::Rename(path, name)
                    }
                }
                Key::Backspace => {
                    self.rename_name.pop();
                    InteractiveAction::None
                }
                Key::Char(ch) if !ch.is_control() && ch != '/' && ch != '\\' => {
                    self.rename_name.push(ch);
                    InteractiveAction::None
                }
                _ => InteractiveAction::None,
            };
        }
        let half_page = (list_height / 2).max(1) as isize;
        if self.search_mode {
            return match key {
                Key::Char('/') => {
                    self.set_search_mode(false);
                    InteractiveAction::None
                }
                Key::Esc => {
                    self.search_query.clear();
                    self.apply_search();
                    self.set_search_mode(false);
                    InteractiveAction::None
                }
                Key::Backspace => {
                    self.search_query.pop();
                    self.apply_search();
                    InteractiveAction::None
                }
                Key::Up | Key::Ctrl('k') | Key::Ctrl('p') => {
                    self.move_cursor(-1);
                    InteractiveAction::None
                }
                Key::Down | Key::Ctrl('j') | Key::Ctrl('n') => {
                    self.move_cursor(1);
                    InteractiveAction::None
                }
                Key::PageUp | Key::Ctrl('u') => {
                    self.move_cursor(-half_page);
                    InteractiveAction::None
                }
                Key::PageDown | Key::Ctrl('d') => {
                    self.move_cursor(half_page);
                    InteractiveAction::None
                }
                Key::Tab => {
                    self.toggle_current();
                    InteractiveAction::None
                }
                Key::Enter => {
                    let targets = self.action_targets();
                    if targets.is_empty() {
                        InteractiveAction::None
                    } else {
                        InteractiveAction::Confirm(targets)
                    }
                }
                Key::Ctrl('c') => InteractiveAction::Cancel,
                Key::Char(ch) => {
                    self.search_query.push(ch);
                    self.apply_search();
                    InteractiveAction::None
                }
                _ => InteractiveAction::None,
            };
        }

        let was_pending_g = self.pending_g;
        self.pending_g = false;
        let action = match key {
            Key::Char('/') => {
                self.set_search_mode(true);
                InteractiveAction::None
            }
            Key::Up | Key::Char('k') | Key::Ctrl('k') | Key::Ctrl('p') => {
                self.move_cursor(-1);
                InteractiveAction::None
            }
            Key::Down | Key::Char('j') | Key::Ctrl('j') | Key::Ctrl('n') => {
                self.move_cursor(1);
                InteractiveAction::None
            }
            Key::PageUp | Key::Ctrl('u') => {
                self.move_cursor(-half_page);
                InteractiveAction::None
            }
            Key::PageDown | Key::Ctrl('d') => {
                self.move_cursor(half_page);
                InteractiveAction::None
            }
            Key::Home => {
                self.cursor = 0;
                InteractiveAction::None
            }
            Key::End => {
                if !self.items.is_empty() {
                    self.cursor = self.items.len() - 1;
                }
                InteractiveAction::None
            }
            Key::Char('g') => {
                if was_pending_g {
                    self.cursor = 0;
                } else {
                    self.pending_g = true;
                }
                InteractiveAction::None
            }
            Key::Char('G') => {
                if !self.items.is_empty() {
                    self.cursor = self.items.len() - 1;
                }
                InteractiveAction::None
            }
            Key::Tab => {
                self.toggle_current();
                InteractiveAction::None
            }
            Key::Char(' ') => {
                self.toggle_current();
                InteractiveAction::None
            }
            Key::Char('o') => match self.view_target() {
                Some(path) => InteractiveAction::Open(path),
                None => InteractiveAction::None,
            },
            Key::Char('r') => match self.items.get(self.cursor).cloned() {
                Some(path) => {
                    self.rename_path = Some(path.clone());
                    self.rename_name.clear();
                    InteractiveAction::None
                }
                None => InteractiveAction::None,
            },
            Key::Char('d') | Key::Ctrl('r') => {
                let targets = self.action_targets();
                if targets.is_empty() {
                    InteractiveAction::None
                } else {
                    InteractiveAction::Delete(targets)
                }
            }
            Key::Enter => {
                let targets = self.action_targets();
                if targets.is_empty() {
                    InteractiveAction::Cancel
                } else {
                    InteractiveAction::Confirm(targets)
                }
            }
            Key::Char('q') | Key::Esc | Key::Ctrl('c') => InteractiveAction::Cancel,
            _ => InteractiveAction::None,
        };

        self.ensure_visible(list_height);
        action
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_else(|| path.to_str().unwrap_or(""))
        .to_string()
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", test))]
fn truncate_to_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

#[cfg(target_os = "macos")]
mod tty {
    use std::ffi::{c_int, c_short, c_uint, c_ushort};
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::unix::io::AsRawFd;

    use super::{display_name, truncate_to_chars, InteractiveState, Key};

    const TCSAFLUSH: c_int = 2;
    const ECHO: usize = 0x8;
    const ICANON: usize = 0x100;
    const ISIG: usize = 0x80;
    const IEXTEN: usize = 0x400;
    const IXON: usize = 0x200;
    const ICRNL: usize = 0x100;
    const BRKINT: usize = 0x2;
    const INPCK: usize = 0x10;
    const ISTRIP: usize = 0x20;
    const OPOST: usize = 0x1;
    const VMIN: usize = 16;
    const VTIME: usize = 17;
    const TIOCGWINSZ: usize = 0x4008_7468;
    const POLLIN: c_short = 0x0001;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Termios {
        c_iflag: usize,
        c_oflag: usize,
        c_cflag: usize,
        c_lflag: usize,
        c_cc: [u8; 20],
        c_ispeed: usize,
        c_ospeed: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Winsize {
        ws_row: c_ushort,
        ws_col: c_ushort,
        ws_xpixel: c_ushort,
        ws_ypixel: c_ushort,
    }

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: c_short,
        revents: c_short,
    }

    extern "C" {
        fn tcgetattr(fd: c_int, termios_p: *mut Termios) -> c_int;
        fn tcsetattr(fd: c_int, optional_actions: c_int, termios_p: *const Termios) -> c_int;
        fn ioctl(fd: c_int, request: usize, ...) -> c_int;
        fn poll(fds: *mut PollFd, nfds: c_uint, timeout: c_int) -> c_int;
    }

    pub struct Tty {
        reader: File,
        writer: File,
        original: Termios,
    }

    impl Tty {
        pub fn open() -> Result<Self, String> {
            let reader = OpenOptions::new()
                .read(true)
                .open("/dev/tty")
                .map_err(|err| format!("Interactive mode requires a terminal (/dev/tty): {err}"))?;
            let mut writer = OpenOptions::new()
                .write(true)
                .open("/dev/tty")
                .map_err(|err| format!("Interactive mode requires a terminal (/dev/tty): {err}"))?;

            let fd = reader.as_raw_fd();
            let mut original = Termios {
                c_iflag: 0,
                c_oflag: 0,
                c_cflag: 0,
                c_lflag: 0,
                c_cc: [0; 20],
                c_ispeed: 0,
                c_ospeed: 0,
            };

            if unsafe { tcgetattr(fd, &mut original) } != 0 {
                return Err(format!(
                    "Failed to read terminal attributes: {}",
                    io::Error::last_os_error()
                ));
            }

            let mut raw = original;
            raw.c_iflag &= !(IXON | ICRNL | BRKINT | INPCK | ISTRIP);
            raw.c_oflag &= !OPOST;
            raw.c_lflag &= !(ECHO | ICANON | ISIG | IEXTEN);
            raw.c_cc[VMIN] = 1;
            raw.c_cc[VTIME] = 0;

            if unsafe { tcsetattr(fd, TCSAFLUSH, &raw) } != 0 {
                return Err(format!(
                    "Failed to enable raw terminal mode: {}",
                    io::Error::last_os_error()
                ));
            }

            let _ = writer.write_all(b"\x1b[?1049h\x1b[?25l");
            let _ = writer.flush();

            Ok(Self {
                reader,
                writer,
                original,
            })
        }

        pub fn size(&self) -> (usize, usize) {
            let mut ws = Winsize::default();
            let rc = unsafe { ioctl(self.writer.as_raw_fd(), TIOCGWINSZ, &mut ws) };
            if rc == 0 && ws.ws_row > 0 && ws.ws_col > 0 {
                (ws.ws_row as usize, ws.ws_col as usize)
            } else {
                (24, 80)
            }
        }

        fn wait_readable(&self, timeout_ms: c_int) -> bool {
            let mut pfd = PollFd {
                fd: self.reader.as_raw_fd(),
                events: POLLIN,
                revents: 0,
            };
            unsafe { poll(&mut pfd, 1, timeout_ms) > 0 }
        }

        fn read_byte(&mut self) -> io::Result<Option<u8>> {
            let mut b = [0u8; 1];
            match self.reader.read(&mut b) {
                Ok(0) => Ok(None),
                Ok(_) => Ok(Some(b[0])),
                Err(err) => Err(err),
            }
        }

        fn read_byte_timeout(&mut self, timeout_ms: c_int) -> io::Result<Option<u8>> {
            if !self.wait_readable(timeout_ms) {
                return Ok(None);
            }
            self.read_byte()
        }

        pub fn read_key(&mut self) -> io::Result<Key> {
            let Some(b) = self.read_byte()? else {
                return Ok(Key::Esc);
            };

            match b {
                b'\r' | b'\n' => Ok(Key::Enter),
                b'\t' => Ok(Key::Tab),
                0x08 | 0x7f => Ok(Key::Backspace),
                0x1b => {
                    let Some(next) = self.read_byte_timeout(25)? else {
                        return Ok(Key::Esc);
                    };
                    if next == b'[' || next == b'O' {
                        let Some(code) = self.read_byte_timeout(25)? else {
                            return Ok(Key::Esc);
                        };
                        match code {
                            b'A' => Ok(Key::Up),
                            b'B' => Ok(Key::Down),
                            b'H' => Ok(Key::Home),
                            b'F' => Ok(Key::End),
                            b'1'..=b'9' => {
                                let mut seq = vec![code];
                                while let Some(ch) = self.read_byte_timeout(25)? {
                                    seq.push(ch);
                                    if ch == b'~' || ch.is_ascii_alphabetic() {
                                        break;
                                    }
                                }
                                match seq.as_slice() {
                                    b"1~" | b"7~" => Ok(Key::Home),
                                    b"4~" | b"8~" => Ok(Key::End),
                                    b"5~" => Ok(Key::PageUp),
                                    b"6~" => Ok(Key::PageDown),
                                    _ => Ok(Key::Esc),
                                }
                            }
                            _ => Ok(Key::Esc),
                        }
                    } else {
                        Ok(Key::Esc)
                    }
                }
                1..=26 => {
                    let ch = (b - 1 + b'a') as char;
                    Ok(Key::Ctrl(ch))
                }
                0x20..=0x7e => Ok(Key::Char(b as char)),
                _ => Ok(Key::Char(' ')),
            }
        }

        pub fn render(
            &mut self,
            state: &mut InteractiveState,
            dir_display: &str,
        ) -> io::Result<()> {
            let (rows, cols) = self.size();
            let list_height = rows.saturating_sub(3).max(1);
            state.ensure_visible(list_height);

            let mut buf = String::with_capacity(2048);
            buf.push_str("\x1b[H\x1b[2J");

            let header = format!(
                "scrnshrt -i  {}  ({} total, {} selected)",
                dir_display,
                state.items.len(),
                state.selected.len()
            );
            buf.push_str("\x1b[1;36m");
            buf.push_str(&truncate_to_chars(&header, cols));
            buf.push_str("\x1b[0m\r\n");

            let end = (state.scroll + list_height).min(state.items.len());
            for row_offset in 0..list_height {
                let idx = state.scroll + row_offset;
                if idx < end {
                    let path = &state.items[idx];
                    let is_cursor = idx == state.cursor;
                    let is_selected = state.is_selected(path);
                    let is_last = state.selected.last().map(|p| p == path).unwrap_or(false);

                    let shown_name = if state.rename_path.as_ref() == Some(path) {
                        format!(
                            "{}{}",
                            state.rename_name,
                            path.extension()
                                .and_then(std::ffi::OsStr::to_str)
                                .map(|ext| format!(".{ext}"))
                                .unwrap_or_default()
                        )
                    } else {
                        display_name(path)
                    };
                    let name = truncate_to_chars(&shown_name, cols.saturating_sub(6));
                    let marker = if is_cursor { "> " } else { "  " };
                    let check = if is_last && state.selected.len() > 1 {
                        "[*] "
                    } else if is_selected {
                        "[x] "
                    } else {
                        "[ ] "
                    };

                    if is_cursor {
                        buf.push_str("\x1b[1;36m");
                        buf.push_str(marker);
                        if is_selected {
                            buf.push_str("\x1b[1;32m");
                        }
                        buf.push_str(check);
                        buf.push_str("\x1b[0;1m");
                        buf.push_str(&name);
                        buf.push_str("\x1b[0m");
                    } else {
                        buf.push_str(marker);
                        if is_selected {
                            buf.push_str("\x1b[32m");
                            buf.push_str(check);
                            buf.push_str("\x1b[0m");
                        } else {
                            buf.push_str("\x1b[2m");
                            buf.push_str(check);
                            buf.push_str("\x1b[0m");
                        }
                        buf.push_str(&name);
                    }
                }
                buf.push_str("\r\n");
            }

            let status_text = if state.rename_path.is_some() {
                "Type new name · Enter save · Esc cancel".to_string()
            } else if !state.search_query.is_empty() {
                format!("Search: {}", state.search_query)
            } else if state.search_mode {
                "Search: ".to_string()
            } else {
                state.status.as_deref().unwrap_or("").to_string()
            };
            if !status_text.is_empty() {
                buf.push_str("\x1b[33m");
                buf.push_str(&truncate_to_chars(&status_text, cols));
                buf.push_str("\x1b[0m");
            }
            buf.push_str("\r\n");

            let help =
                "j/k move · / search · space select · o annotate · r rename · d trash · enter copy file name · q quit";
            buf.push_str("\x1b[2m");
            buf.push_str(&truncate_to_chars(help, cols));
            buf.push_str("\x1b[0m");

            self.writer.write_all(buf.as_bytes())?;
            self.writer.flush()
        }
    }

    impl Drop for Tty {
        fn drop(&mut self) {
            let _ = self.writer.write_all(b"\x1b[?25h\x1b[?1049l");
            let _ = self.writer.flush();
            let _ = unsafe { tcsetattr(self.reader.as_raw_fd(), TCSAFLUSH, &self.original) };
        }
    }
}

#[cfg(target_os = "macos")]
fn run_interactive(config: &ScreencaptureConfig) -> Result<i32, String> {
    let screenshots = find_screenshots(config, has_screenshot_xattr)?;
    if screenshots.is_empty() {
        eprintln!(
            "No screenshot files found in '{}'.",
            config.location.display()
        );
        return Ok(1);
    }

    let dir_display = fs::canonicalize(&config.location)
        .unwrap_or_else(|_| config.location.clone())
        .display()
        .to_string();

    let mut state = InteractiveState::new(screenshots);
    let mut terminal = tty::Tty::open()?;

    let outcome = loop {
        terminal
            .render(&mut state, &dir_display)
            .map_err(|err| format!("Failed to draw interactive UI: {err}"))?;

        let (rows, _) = terminal.size();
        let list_height = rows.saturating_sub(3).max(1);

        let key = terminal
            .read_key()
            .map_err(|err| format!("Failed to read key input: {err}"))?;

        match state.handle_key(key, list_height) {
            InteractiveAction::None => {}
            InteractiveAction::Cancel => break None,
            InteractiveAction::Confirm(targets) => break Some(targets),
            InteractiveAction::Open(path) => match open_with_default_app(&path) {
                Ok(()) => {
                    state.status = Some(format!("Opened: {}", display_name(&path)));
                }
                Err(err) => {
                    state.status = Some(format!("Error: {err}"));
                }
            },
            InteractiveAction::Rename(path, name) => rename_screenshot(&mut state, path, name),
            InteractiveAction::Delete(targets) => match trash_files(&targets) {
                Ok(()) => {
                    let count = targets.len();
                    let noun = if count == 1 {
                        "screenshot"
                    } else {
                        "screenshots"
                    };
                    state.remove_paths(&targets);
                    if state.items.is_empty() {
                        drop(terminal);
                        eprintln!(
                            "Moved {count} {noun} to Trash. No screenshot files left in '{}'.",
                            config.location.display()
                        );
                        return Ok(0);
                    }
                    state.status = Some(format!("Moved {count} {noun} to Trash."));
                }
                Err(err) => {
                    state.status = Some(format!("Error: {err}"));
                }
            },
        }
    };

    drop(terminal);

    match outcome {
        Some(targets) => {
            let formatted = format_quoted_csv(&targets);
            copy_to_pasteboard(&formatted)?;
            println!("{formatted}");
            Ok(0)
        }
        None => Ok(130),
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod crossterm_tty {
    use std::io::{self, Write};

    use crossterm::cursor::{Hide, Show};
    use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
    use crossterm::execute;
    use crossterm::terminal::{
        self, disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
    };

    use super::{display_name, truncate_to_chars, InteractiveState, Key};

    pub struct Tty {
        writer: io::Stderr,
    }

    impl Tty {
        pub fn open() -> Result<Self, String> {
            enable_raw_mode()
                .map_err(|err| format!("Interactive mode requires a terminal: {err}"))?;

            let mut writer = io::stderr();
            if let Err(err) = execute!(writer, EnterAlternateScreen, Hide) {
                let _ = disable_raw_mode();
                return Err(format!("Failed to initialize interactive terminal: {err}"));
            }
            Ok(Self { writer })
        }

        pub fn size(&self) -> (usize, usize) {
            terminal::size()
                .map(|(cols, rows)| (rows as usize, cols as usize))
                .unwrap_or((24, 80))
        }

        pub fn read_key(&mut self) -> io::Result<Key> {
            loop {
                let Event::Key(event) = event::read()? else {
                    continue;
                };
                if event.kind == KeyEventKind::Release {
                    continue;
                }

                let key = match event.code {
                    KeyCode::Up => Key::Up,
                    KeyCode::Down => Key::Down,
                    KeyCode::PageUp => Key::PageUp,
                    KeyCode::PageDown => Key::PageDown,
                    KeyCode::Home => Key::Home,
                    KeyCode::End => Key::End,
                    KeyCode::Tab | KeyCode::BackTab => Key::Tab,
                    KeyCode::Backspace => Key::Backspace,
                    KeyCode::Enter => Key::Enter,
                    KeyCode::Esc => Key::Esc,
                    KeyCode::Char(ch) if event.modifiers.contains(KeyModifiers::CONTROL) => {
                        Key::Ctrl(ch.to_ascii_lowercase())
                    }
                    KeyCode::Char(ch) => Key::Char(ch),
                    _ => continue,
                };
                return Ok(key);
            }
        }

        pub fn render(
            &mut self,
            state: &mut InteractiveState,
            dir_display: &str,
        ) -> io::Result<()> {
            let (rows, cols) = self.size();
            let list_height = rows.saturating_sub(3).max(1);
            state.ensure_visible(list_height);

            let mut buf = String::with_capacity(2048);
            buf.push_str("\x1b[H\x1b[2J");

            let header = format!(
                "scrnshrt -i  {}  ({} total, {} selected)",
                dir_display,
                state.items.len(),
                state.selected.len()
            );
            buf.push_str("\x1b[1;36m");
            buf.push_str(&truncate_to_chars(&header, cols));
            buf.push_str("\x1b[0m\r\n");

            let end = (state.scroll + list_height).min(state.items.len());
            for row_offset in 0..list_height {
                let idx = state.scroll + row_offset;
                if idx < end {
                    let path = &state.items[idx];
                    let is_cursor = idx == state.cursor;
                    let is_selected = state.is_selected(path);
                    let is_last = state.selected.last().is_some_and(|p| p == path);
                    let shown_name = if state.rename_path.as_ref() == Some(path) {
                        format!(
                            "{}{}",
                            state.rename_name,
                            path.extension()
                                .and_then(std::ffi::OsStr::to_str)
                                .map(|ext| format!(".{ext}"))
                                .unwrap_or_default()
                        )
                    } else {
                        display_name(path)
                    };
                    let name = truncate_to_chars(&shown_name, cols.saturating_sub(6));
                    let marker = if is_cursor { "> " } else { "  " };
                    let check = if is_last && state.selected.len() > 1 {
                        "[*] "
                    } else if is_selected {
                        "[x] "
                    } else {
                        "[ ] "
                    };

                    if is_cursor {
                        buf.push_str("\x1b[1;36m");
                        buf.push_str(marker);
                        if is_selected {
                            buf.push_str("\x1b[1;32m");
                        }
                        buf.push_str(check);
                        buf.push_str("\x1b[0;1m");
                        buf.push_str(&name);
                        buf.push_str("\x1b[0m");
                    } else {
                        buf.push_str(marker);
                        if is_selected {
                            buf.push_str("\x1b[32m");
                        } else {
                            buf.push_str("\x1b[2m");
                        }
                        buf.push_str(check);
                        buf.push_str("\x1b[0m");
                        buf.push_str(&name);
                    }
                }
                buf.push_str("\r\n");
            }

            let status_text = if state.rename_path.is_some() {
                "Type new name · Enter save · Esc cancel".to_string()
            } else if !state.search_query.is_empty() || state.search_mode {
                format!("Search: {}", state.search_query)
            } else {
                state.status.as_deref().unwrap_or("").to_string()
            };
            if !status_text.is_empty() {
                buf.push_str("\x1b[33m");
                buf.push_str(&truncate_to_chars(&status_text, cols));
                buf.push_str("\x1b[0m");
            }
            buf.push_str("\r\n");
            buf.push_str("\x1b[2m");
            buf.push_str(&truncate_to_chars(
                "j/k move · / search · space select · o annotate · r rename · d trash · enter copy file name · q quit",
                cols,
            ));
            buf.push_str("\x1b[0m");

            self.writer.write_all(buf.as_bytes())?;
            self.writer.flush()
        }
    }

    impl Drop for Tty {
        fn drop(&mut self) {
            let _ = execute!(self.writer, Show, LeaveAlternateScreen);
            let _ = disable_raw_mode();
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn run_crossterm_interactive(config: &ScreencaptureConfig) -> Result<i32, String> {
    let screenshots = find_screenshots(config, has_screenshot_xattr)?;
    if screenshots.is_empty() {
        eprintln!(
            "No screenshot files found in '{}'.",
            config.location.display()
        );
        return Ok(1);
    }

    let dir_display = fs::canonicalize(&config.location)
        .unwrap_or_else(|_| config.location.clone())
        .display()
        .to_string();
    let mut state = InteractiveState::new(screenshots);
    let mut terminal = crossterm_tty::Tty::open()?;

    let outcome = loop {
        terminal
            .render(&mut state, &dir_display)
            .map_err(|err| format!("Failed to draw interactive UI: {err}"))?;
        let (rows, _) = terminal.size();
        let list_height = rows.saturating_sub(3).max(1);
        let key = terminal
            .read_key()
            .map_err(|err| format!("Failed to read key input: {err}"))?;

        match state.handle_key(key, list_height) {
            InteractiveAction::None => {}
            InteractiveAction::Cancel => break None,
            InteractiveAction::Confirm(targets) => break Some(targets),
            InteractiveAction::Open(path) => match open_with_default_app(&path) {
                Ok(()) => state.status = Some(format!("Opened: {}", display_name(&path))),
                Err(err) => state.status = Some(format!("Error: {err}")),
            },
            InteractiveAction::Rename(path, name) => rename_screenshot(&mut state, path, name),
            InteractiveAction::Delete(targets) => match trash_files(&targets) {
                Ok(()) => {
                    let count = targets.len();
                    let trash_name = if cfg!(target_os = "windows") {
                        "Recycle Bin"
                    } else {
                        "Trash"
                    };
                    state.remove_paths(&targets);
                    if state.items.is_empty() {
                        drop(terminal);
                        eprintln!(
                            "Moved {count} screenshot(s) to {trash_name}. No screenshot files left in '{}'.",
                            config.location.display()
                        );
                        return Ok(0);
                    }
                    state.status = Some(format!("Moved {count} screenshot(s) to {trash_name}."));
                }
                Err(err) => state.status = Some(format!("Error: {err}")),
            },
        }
    };

    drop(terminal);
    match outcome {
        Some(targets) => {
            let formatted = format_quoted_csv(&targets);
            copy_to_pasteboard(&formatted)?;
            println!("{formatted}");
            Ok(0)
        }
        None => Ok(130),
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn run_interactive(config: &ScreencaptureConfig) -> Result<i32, String> {
    run_crossterm_interactive(config)
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn run_interactive(_config: &ScreencaptureConfig) -> Result<i32, String> {
    Err("Interactive mode is supported only on macOS, Windows, and Linux.".to_string())
}

fn run() -> Result<i32, String> {
    let opts = parse_args(env::args().skip(1))?;

    if opts.show_help {
        print_help();
        return Ok(0);
    }
    if opts.show_version {
        println!("scrnshrt {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }

    let config = load_config()?;

    if opts.interactive {
        return run_interactive(&config);
    }

    if opts.print_dir {
        let dir = fs::canonicalize(&config.location).unwrap_or(config.location);
        println!("{}", dir.display());
        return Ok(0);
    }

    if opts.clean {
        let screenshots = find_screenshots(&config, has_screenshot_xattr)?;
        if screenshots.is_empty() {
            println!(
                "No screenshot files found in '{}'.",
                config.location.display()
            );
            return Ok(0);
        }

        trash_files(&screenshots)?;
        let count = screenshots.len();
        let noun = if count == 1 {
            "screenshot"
        } else {
            "screenshots"
        };
        for path in &screenshots {
            println!("{}", path.display());
        }
        println!("Moved {count} {noun} to Trash.");
        return Ok(0);
    }

    let latest = find_latest_screenshot(&config, has_screenshot_xattr)?;
    let path_str = latest.to_string_lossy().into_owned();

    copy_to_pasteboard(&path_str)?;
    println!("{path_str}");

    if opts.open {
        open_in_preview(&latest)?;
    }

    Ok(0)
}

fn main() {
    match run() {
        Ok(code) => {
            if code != 0 {
                std::process::exit(code);
            }
        }
        Err(err) => {
            eprintln!("scrnshrt: {err}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!("scrnshrt-test-{label}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_cli_flags() {
        assert_eq!(
            parse_args(Vec::<&str>::new()).unwrap(),
            CliOptions {
                open: false,
                clean: false,
                print_dir: false,
                interactive: false,
                show_help: false,
                show_version: false
            }
        );
        assert!(parse_args(["-o"]).unwrap().open);
        assert!(parse_args(["--open"]).unwrap().open);
        assert!(parse_args(["-i"]).unwrap().interactive);
        assert!(parse_args(["--interactive"]).unwrap().interactive);
        assert!(parse_args(["-c"]).unwrap().clean);
        assert!(parse_args(["--clean"]).unwrap().clean);
        assert!(parse_args(["-d"]).unwrap().print_dir);
        assert!(parse_args(["--dir"]).unwrap().print_dir);
        assert!(parse_args(["-c", "-o"]).is_err());
        assert!(parse_args(["-d", "-o"]).is_err());
        assert!(parse_args(["-d", "-c"]).is_err());
        assert!(parse_args(["-i", "-o"]).is_err());
        assert!(parse_args(["-i", "-c"]).is_err());
        assert!(parse_args(["-i", "-d"]).is_err());
        assert!(parse_args(["-h"]).unwrap().show_help);
        assert!(parse_args(["--help"]).unwrap().show_help);
        assert!(parse_args(["-V"]).unwrap().show_version);
        assert!(parse_args(["--version"]).unwrap().show_version);
        assert!(parse_args(["--unknown"]).is_err());
    }

    #[test]
    fn formats_quoted_csv_paths() {
        assert_eq!(
            format_quoted_csv(&[PathBuf::from(
                "/Users/qingyun/Desktop/Screenshot 2026-12-18 at 6.16.39\u{202F}PM.png"
            )]),
            "\"/Users/qingyun/Desktop/Screenshot 2026-12-18 at 6.16.39\u{202F}PM.png\""
        );
        assert_eq!(
            format_quoted_csv(&[PathBuf::from("/tmp/a.png"), PathBuf::from("/tmp/b.png")]),
            "\"/tmp/a.png\", \"/tmp/b.png\""
        );
        assert_eq!(
            format_quoted_csv(&[PathBuf::from("/tmp/a\"b\\c.png")]),
            "\"/tmp/a\\\"b\\\\c.png\""
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn finder_trash_preserves_screenshot_unicode_filename() {
        let path =
            Path::new("/Users/qingyun/Desktop/Screenshot 2026-12-19 at 9.01.47\u{202F}PM.png");
        let command = finder_trash_command(path);
        let args: Vec<_> = command.get_args().collect();

        assert_eq!(command.get_program(), OsStr::new("/usr/bin/osascript"));
        assert_eq!(args[0], OsStr::new("-e"));
        assert!(args[1].to_string_lossy().contains("Finder"));
        assert_eq!(args[2], path.as_os_str());
        assert!(args[2].to_string_lossy().contains('\u{202F}'));
    }

    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    #[test]
    fn interactive_vim_navigation_and_selection() {
        let items = vec![
            PathBuf::from("/d/1.png"),
            PathBuf::from("/d/2.png"),
            PathBuf::from("/d/3.png"),
            PathBuf::from("/d/4.png"),
        ];
        let mut state = InteractiveState::new(items.clone());

        // j moves down; Space selects item 2 and advances.
        assert_eq!(state.handle_key(Key::Char('j'), 2), InteractiveAction::None);
        assert_eq!(state.cursor, 1);
        state.handle_key(Key::Char(' '), 2);
        assert_eq!(state.selected, vec![items[1].clone()]);
        assert_eq!(state.cursor, 2);

        state.handle_key(Key::Char('G'), 2);
        assert_eq!(state.cursor, 3);
        assert_eq!(state.scroll, 2);
        state.handle_key(Key::Char(' '), 2);
        assert_eq!(state.selected, vec![items[1].clone(), items[3].clone()]);

        // o targets the most recently selected item (item 4), even after moving away.
        state.handle_key(Key::Char('g'), 2);
        state.handle_key(Key::Char('g'), 2);
        assert_eq!(state.cursor, 0);
        assert_eq!(state.scroll, 0);
        assert_eq!(
            state.handle_key(Key::Char('o'), 2),
            InteractiveAction::Open(items[3].clone())
        );

        // Enter confirms all selected items in selection order.
        assert_eq!(
            state.handle_key(Key::Enter, 2),
            InteractiveAction::Confirm(vec![items[1].clone(), items[3].clone()])
        );

        // d with selections targets all selected items and clamps cursor on removal.
        assert_eq!(
            state.handle_key(Key::Char('d'), 2),
            InteractiveAction::Delete(vec![items[1].clone(), items[3].clone()])
        );
        state.remove_paths(&[items[1].clone(), items[3].clone()]);
        assert_eq!(state.items, vec![items[0].clone(), items[2].clone()]);
        assert!(state.selected.is_empty());

        // With nothing selected, o/d and Enter fall back to the highlighted item.
        state.handle_key(Key::Char('k'), 2);
        assert_eq!(
            state.handle_key(Key::Char('o'), 2),
            InteractiveAction::Open(items[0].clone())
        );
        assert_eq!(
            state.handle_key(Key::Char('d'), 2),
            InteractiveAction::Delete(vec![items[0].clone()])
        );
        assert_eq!(
            state.handle_key(Key::Enter, 2),
            InteractiveAction::Confirm(vec![items[0].clone()])
        );

        // Cancel key.
        assert_eq!(
            state.handle_key(Key::Char('q'), 2),
            InteractiveAction::Cancel
        );
        assert_eq!(
            state.handle_key(Key::Ctrl('c'), 2),
            InteractiveAction::Cancel
        );
    }

    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    #[test]
    fn escape_cancels_inline_rename_and_keeps_picker_open() {
        let original = PathBuf::from("/d/Screenshot 1.png");
        let mut state = InteractiveState::new(vec![original.clone()]);

        assert_eq!(state.handle_key(Key::Char('r'), 5), InteractiveAction::None);
        assert_eq!(state.handle_key(Key::Char('n'), 5), InteractiveAction::None);
        assert_eq!(state.handle_key(Key::Char('e'), 5), InteractiveAction::None);
        assert_eq!(state.rename_name, "ne");

        assert_eq!(state.handle_key(Key::Esc, 5), InteractiveAction::None);
        assert!(state.rename_path.is_none());
        assert!(state.rename_name.is_empty());
        assert_eq!(state.items, vec![original.clone()]);

        // A subsequent picker command is handled normally after the single Esc.
        assert_eq!(
            state.handle_key(Key::Char('q'), 5),
            InteractiveAction::Cancel
        );
    }

    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    #[test]
    fn interactive_toggle_deselect_updates_last_selected() {
        let items = vec![
            PathBuf::from("/d/1.png"),
            PathBuf::from("/d/2.png"),
            PathBuf::from("/d/3.png"),
        ];
        let mut state = InteractiveState::new(items.clone());

        // Select 1, then 2.
        state.handle_key(Key::Char(' '), 5);
        state.handle_key(Key::Char(' '), 5);
        assert_eq!(state.view_target(), Some(items[1].clone()));

        // Move back up to 2 and deselect it; last selected reverts to 1.
        state.handle_key(Key::Char('k'), 5);
        state.handle_key(Key::Char(' '), 5);
        assert_eq!(state.selected, vec![items[0].clone()]);
        assert_eq!(state.view_target(), Some(items[0].clone()));
    }

    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    #[test]
    fn interactive_search_and_half_page() {
        let items: Vec<PathBuf> = (0..10)
            .map(|i| PathBuf::from(format!("/d/{i}.png")))
            .collect();
        let mut state = InteractiveState::new(items);

        state.handle_key(Key::Ctrl('d'), 6); // half_page = 3
        assert_eq!(state.cursor, 3);
        state.handle_key(Key::Ctrl('u'), 6);
        assert_eq!(state.cursor, 0);

        assert_eq!(state.handle_key(Key::Char('/'), 6), InteractiveAction::None);
        assert!(state.search_mode);
        state.handle_key(Key::Char('j'), 6);
        state.handle_key(Key::Char('p'), 6);
        assert_eq!(state.search_query, "jp");
        assert!(state.items.is_empty());
        assert_eq!(state.handle_key(Key::Enter, 6), InteractiveAction::None);
        state.handle_key(Key::Backspace, 6);
        assert_eq!(state.search_query, "j");
        assert_eq!(state.items.len(), 0);

        assert_eq!(state.handle_key(Key::Char('/'), 6), InteractiveAction::None);
        assert!(!state.search_mode);
        assert_eq!(state.search_query, "j");
        assert!(state.items.is_empty());
        assert_eq!(state.handle_key(Key::Char('/'), 6), InteractiveAction::None);
        assert!(state.search_mode);
        assert_eq!(state.search_query, "j");

        state.handle_key(Key::Esc, 6);
        assert_eq!(state.search_query, "");
        assert_eq!(state.items.len(), 10);
        assert!(!state.search_mode);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn truncates_unicode_safely() {
        assert_eq!(
            truncate_to_chars("Screenshot\u{202F}PM.png", 50),
            "Screenshot\u{202F}PM.png"
        );
        assert_eq!(truncate_to_chars("截屏2026-12-18.png", 5), "截屏20…");
        assert_eq!(truncate_to_chars("abc", 1), "…");
        assert_eq!(truncate_to_chars("abc", 0), "");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn expands_tilde_paths() {
        let home = Path::new("/Users/tester");
        assert_eq!(
            expand_tilde("~", Some(home)),
            PathBuf::from("/Users/tester")
        );
        assert_eq!(
            expand_tilde("~/Pictures/Screenshots", Some(home)),
            PathBuf::from("/Users/tester/Pictures/Screenshots")
        );
        assert_eq!(
            expand_tilde("/tmp/shots", Some(home)),
            PathBuf::from("/tmp/shots")
        );
    }

    #[test]
    fn resolves_windows_screenshot_directory() {
        let home = Path::new("profile");
        assert_eq!(
            windows_screenshot_directory(home, None),
            home.join("OneDrive").join("Pictures").join("Screenshots")
        );
        assert_eq!(
            windows_screenshot_directory(home, Some(PathBuf::from("custom shots"))),
            PathBuf::from("custom shots")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn resolves_linux_screenshot_directory() {
        let pictures = make_temp_dir("linux-pictures");
        assert_eq!(linux_screenshot_directory(&pictures, None), pictures);
        assert_eq!(
            linux_screenshot_directory(&pictures, Some(PathBuf::from("custom shots"))),
            PathBuf::from("custom shots")
        );

        let screenshots = pictures.join("Screenshots");
        fs::create_dir(&screenshots).unwrap();
        assert_eq!(linux_screenshot_directory(&pictures, None), screenshots);

        fs::remove_dir_all(&pictures).unwrap();
    }

    #[test]
    fn matches_names_and_extensions() {
        assert!(matches_screenshot_name(
            "Screenshot 2026-12-18 at 6.16.39\u{202F}PM.png",
            None
        ));
        assert!(matches_screenshot_name("Screenshot (1).png", None));
        assert!(matches_screenshot_name("screenshot_2026-12-18.png", None));
        assert!(matches_screenshot_name("screenshot (2).png", None));
        assert!(matches_screenshot_name(
            "Screen Shot 2022-01-01 at 12.00.00 PM.png",
            None
        ));
        assert!(matches_screenshot_name("MyShot 001.jpg", Some("MyShot")));
        assert!(!matches_screenshot_name("vacation.png", None));

        assert!(has_supported_extension(Path::new("a.PNG"), None));
        assert!(has_supported_extension(Path::new("a.heic"), None));
        assert!(has_supported_extension(Path::new("a.webp"), Some("webp")));
        assert!(!has_supported_extension(Path::new("notes.txt"), None));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn converts_extended_paths_for_windows_fileio() {
        assert_eq!(
            windows_fileio_path(Path::new(r"\\?\C:\shots\image.png")),
            PathBuf::from(r"C:\shots\image.png")
        );
        assert_eq!(
            windows_fileio_path(Path::new(r"\\?\UNC\server\share\image.png")),
            PathBuf::from(r"\\server\share\image.png")
        );
        assert_eq!(
            windows_fileio_path(Path::new(r"C:\shots\image.png")),
            PathBuf::from(r"C:\shots\image.png")
        );
    }

    #[test]
    fn picks_newest_screenshot_and_ignores_unrelated_files() {
        let dir = make_temp_dir("latest");
        let older = dir.join("Screenshot 2026-12-18 at 1.00.00\u{202F}PM.png");
        let newer = dir.join("Screenshot 2026-12-18 at 2.00.00\u{202F}PM.png");
        let unrelated = dir.join("random_image.png");
        let hidden = dir.join(".Screenshot hidden.png");

        fs::write(&older, b"old").unwrap();
        thread::sleep(Duration::from_millis(25));
        fs::write(&newer, b"new").unwrap();
        thread::sleep(Duration::from_millis(25));
        fs::write(&unrelated, b"other").unwrap();
        fs::write(&hidden, b"hidden").unwrap();

        let config = ScreencaptureConfig {
            location: dir.clone(),
            custom_name: None,
            custom_type: None,
        };

        let all = find_screenshots(&config, |_| false).unwrap();
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        assert_eq!(
            all,
            vec![
                fs::canonicalize(&unrelated).unwrap(),
                fs::canonicalize(&newer).unwrap(),
                fs::canonicalize(&older).unwrap(),
            ]
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            all,
            vec![
                fs::canonicalize(&newer).unwrap(),
                fs::canonicalize(&older).unwrap(),
            ]
        );
        let found = find_latest_screenshot(&config, |_| false).unwrap();
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        assert_eq!(found, fs::canonicalize(&unrelated).unwrap());
        #[cfg(target_os = "macos")]
        assert_eq!(found, fs::canonicalize(&newer).unwrap());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn detects_windows_default_screenshot_names() {
        let dir = make_temp_dir("windows-names");
        let numbered = dir.join("Screenshot (1).png");
        let underscored = dir.join("screenshot_2026-12-18.png");
        let unrelated = dir.join("holiday.png");

        fs::write(&numbered, b"numbered").unwrap();
        fs::write(&underscored, b"underscored").unwrap();
        fs::write(&unrelated, b"unrelated").unwrap();

        let config = ScreencaptureConfig {
            location: dir.clone(),
            custom_name: None,
            custom_type: None,
        };
        let found = find_screenshots(&config, |_| false).unwrap();
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        assert_eq!(found.len(), 3);
        #[cfg(target_os = "macos")]
        assert_eq!(found.len(), 2);
        assert!(found.contains(&fs::canonicalize(numbered).unwrap()));
        assert!(found.contains(&fs::canonicalize(underscored).unwrap()));
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        assert!(found.contains(&fs::canonicalize(unrelated).unwrap()));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn detects_renamed_images_for_windows_and_macos_policies() {
        let renamed = Path::new("renamed.png");
        assert!(is_screenshot_candidate(
            "renamed.png",
            renamed,
            None,
            true,
            &|_| false
        ));
        assert!(is_screenshot_candidate(
            "renamed.png",
            renamed,
            None,
            false,
            &|path| path == renamed
        ));
        assert!(!is_screenshot_candidate(
            "renamed.png",
            renamed,
            None,
            false,
            &|_| false
        ));
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    #[test]
    fn detects_renamed_images_in_permissive_screenshot_directory() {
        let dir = make_temp_dir("windows-renamed");
        let renamed = dir.join("renamed.png");
        fs::write(&renamed, b"image").unwrap();

        let config = ScreencaptureConfig {
            location: dir.clone(),
            custom_name: None,
            custom_type: None,
        };
        assert_eq!(
            find_screenshots(&config, |_| false).unwrap(),
            vec![fs::canonicalize(&renamed).unwrap()]
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn xattr_identifies_localized_or_renamed_screenshots() {
        let dir = make_temp_dir("xattr");
        let named = dir.join("Screenshot 2026-12-18 at 1.00.00\u{202F}PM.png");
        let xattr_shot = dir.join("renamed.png");

        fs::write(&named, b"old").unwrap();
        fs::rename(&named, &xattr_shot).unwrap();

        let config = ScreencaptureConfig {
            location: dir.clone(),
            custom_name: None,
            custom_type: None,
        };

        let xattr_target = xattr_shot.clone();
        let found = find_latest_screenshot(&config, |p| p == xattr_target).unwrap();
        assert_eq!(found, fs::canonicalize(&xattr_shot).unwrap());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn returns_error_when_no_screenshots_exist() {
        let dir = make_temp_dir("empty");
        fs::write(dir.join("notes.txt"), b"hello").unwrap();

        let config = ScreencaptureConfig {
            location: dir.clone(),
            custom_name: None,
            custom_type: None,
        };

        assert!(find_screenshots(&config, |_| false).unwrap().is_empty());
        assert!(find_latest_screenshot(&config, |_| false).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
