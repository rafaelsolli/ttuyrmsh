//! Handing things to the desktop: a link to the browser, a file to its
//! viewer. `xdg-open` on Linux, `open` on macOS, the shell on Windows.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result};

/// A link, in the system's browser (or mail program).
pub fn open_url(url: &str) -> Result<()> {
    // Windows' shell and macOS' `open` run whatever they are given a path to: only links
    #[cfg(any(windows, target_os = "macos"))]
    if !is_link(url) {
        anyhow::bail!("not a link: {url}");
    }
    open(url)
}

/// A file, in the system's viewer. On Windows and macOS "opening" a program or a
/// script runs it, so only documents open; the rest is shown in its folder.
pub fn open_file(path: &Path) -> Result<()> {
    #[cfg(windows)]
    if !is_document(path) {
        use std::os::windows::process::CommandExt;
        // a Windows path has no quotes in it
        Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn().context("opening the folder")?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    if !is_document(path) {
        Command::new("open").arg("-R").arg(path).status().context("opening the folder")?;
        return Ok(());
    }
    open(&path.to_string_lossy())
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn is_link(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    ["https://", "http://", "mailto:"].iter().any(|s| u.starts_with(s))
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn is_document(path: &Path) -> bool {
    const KNOWN: &[&str] = &[
        "pdf", "txt", "md", "csv", "json", "log", "rtf", "png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "mp3", "m4a", "wav", "ogg",
        "mp4", "mov", "webm", "mkv", "avi", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "zip",
    ];
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| KNOWN.contains(&e.to_ascii_lowercase().as_str()))
}

#[cfg(not(windows))]
fn open(target: &str) -> Result<()> {
    use std::process::Stdio;
    const OPEN: &str = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    Command::new(OPEN)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("running {OPEN}"))?;
    Ok(())
}

#[cfg(windows)]
fn open(target: &str) -> Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file) = (wide("open"), wide(target));
    // SAFETY: both strings end in NUL and outlive the call; the rest may be null
    let code = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    // "greater than 32" is how it says it worked
    anyhow::ensure!(code as usize > 32, "Windows could not open {target} ({})", code as usize);
    Ok(())
}

/// Whether you are at the computer: a key or click here (`last_ms`, Unix
/// time) or, as Teams' own app counts it, in any other program within
/// `within`. Where the system does not say, only what came here counts.
pub async fn at_computer(last_ms: u64, within: Duration) -> bool {
    let here = Duration::from_millis((chrono::Utc::now().timestamp_millis() as u64).saturating_sub(last_ms));
    if here < within {
        return true;
    }
    tokio::task::spawn_blocking(idle).await.ok().flatten().is_some_and(|i| i < within)
}

/// How long the whole computer has been without a key, click or pointer
/// move. Only how long: never which key nor where.
#[cfg(target_os = "linux")]
fn idle() -> Option<Duration> {
    use std::sync::Mutex;
    use zbus::blocking::Connection;
    // GNOME's (Wayland lets no program see the others' input)
    const SERVICE: &str = "org.gnome.Mutter.IdleMonitor";
    static BUS: Mutex<Option<Connection>> = Mutex::new(None);
    let mut bus = BUS.lock().ok()?;
    if bus.is_none() {
        *bus = Connection::session().ok();
    }
    let ms = bus
        .as_ref()?
        .call_method(Some(SERVICE), "/org/gnome/Mutter/IdleMonitor/Core", Some(SERVICE), "GetIdletime", &())
        .and_then(|r| r.body().deserialize::<u64>());
    if ms.is_err() {
        // the next time, a new connection
        *bus = None;
    }
    ms.ok().map(Duration::from_millis)
}

#[cfg(windows)]
fn idle() -> Option<Duration> {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut last = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: a struct of the size it says, only written to during the call
    let now = unsafe { (GetLastInputInfo(&mut last) != 0).then(|| GetTickCount()) }?;
    // both start again at 0 every 49 days
    Some(Duration::from_millis(now.wrapping_sub(last.dwTime).into()))
}

#[cfg(target_os = "macos")]
fn idle() -> Option<Duration> {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
    }
    const HID_SYSTEM: i32 = 1;
    const ANY_INPUT: u32 = !0;
    // SAFETY: two numbers in, one out
    Duration::try_from_secs_f64(unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM, ANY_INPUT) }).ok()
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn idle() -> Option<Duration> {
    None
}

/// `cmd` without a console window of its own (the GUI has none to share).
pub fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_key_here_is_enough() {
        let now = chrono::Utc::now().timestamp_millis() as u64;
        assert!(at_computer(now, Duration::from_secs(60)).await);
        // nothing is within no time at all, whatever the system says
        assert!(!at_computer(now - 1000, Duration::ZERO).await);
    }

    /// Needs a GNOME session: `cargo test -p ttuyrmsh-core -- --ignored the_desktop`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn the_desktop_says_how_long() {
        let first = idle().expect("GNOME's idle time");
        println!("idle for {first:?}");
        assert!(idle().is_some(), "the same connection again");
    }

    #[test]
    fn programs_do_not_open() {
        assert!(is_document(Path::new("a/Relatório.PDF")) && is_document(Path::new("foto.jpeg")));
        for p in ["a.exe", "a.pdf.exe", "a.bat", "a.js", "a.lnk", "a.hta", "a.url", "a"] {
            assert!(!is_document(Path::new(p)), "{p}");
        }
        assert!(is_link("HTTPS://example.com") && is_link("mailto:ana@example.com"));
        for u in ["C:\\a.exe", "file:///c:/a.exe", "\\\\host\\a.exe", "ms-msdt:/id"] {
            assert!(!is_link(u), "{u}");
        }
    }
}
