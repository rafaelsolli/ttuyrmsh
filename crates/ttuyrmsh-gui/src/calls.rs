//! Calls in the GUI: the TUI's program runs the call (`ttuyrmsh call
//! --meeting <link> --events`), a process of its own, so the media stack
//! (WebRTC) is loaded only while a call runs and never in the GUI. Its
//! news come as JSON lines, emitted to the page as `call`; the page's asks
//! go back as words (mute, camera, screen, admit, look, hangup). The GUI closing closes its
//! input: the call hangs up.

use std::io::{BufRead, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Mutex, OnceLock};

use tauri::{AppHandle, Emitter};

/// The running call's input, while one runs.
static RUNNING: Mutex<Option<ChildStdin>> = Mutex::new(None);

/// Whether the program next to us can run calls (built with them).
#[tauri::command(async)]
pub fn call_available() -> bool {
    static CAN: OnceLock<bool> = OnceLock::new();
    *CAN.get_or_init(|| {
        let Some(exe) = crate::claude::tui_exe() else { return false };
        let mut cmd = Command::new(exe);
        cmd.args(["call", "--help"]).stdin(Stdio::null()).stderr(Stdio::null());
        ttuyrmsh_core::system::no_window(&mut cmd);
        cmd.output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("--camera-off"))
    })
}

/// Joins the meeting of `url`, the microphone on if `mic`.
#[tauri::command]
pub fn call_join(h: AppHandle, url: String, mic: bool) -> Result<(), String> {
    let mut running = RUNNING.lock().map_err(|e| e.to_string())?;
    if running.is_some() {
        return Err("you are in a call already".into());
    }
    let exe = crate::claude::tui_exe().ok_or("the ttuyrmsh program (it runs calls) isn't installed")?;
    let mut cmd = Command::new(exe);
    // video in (the others' cameras) and our camera ready, off until asked
    cmd.args(["call", "--meeting", &url, "--events", "--video", "--camera", "--camera-off"]);
    if mic {
        cmd.arg("--mic");
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    ttuyrmsh_core::system::no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("starting the call: {e}"))?;
    *running = child.stdin.take();
    let out = child.stdout.take().ok_or("the call has no output")?;
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                let _ = h.emit("call", v);
            }
        }
        let code = child.wait().ok().and_then(|s| s.code());
        if let Ok(mut r) = RUNNING.lock() {
            *r = None;
        }
        let _ = h.emit("call", serde_json::json!({ "type": "exit", "code": code }));
    });
    Ok(())
}

/// An ask of the running call: "mute", "camera", "screen" (on/off), "admit",
/// "look <mri>" (whose camera is shown big; alone, nobody's), "hangup".
#[tauri::command]
pub fn call_send(what: String) -> Result<(), String> {
    let look = what == "look" || (what.starts_with("look ") && !what.contains(['\n', '\r']));
    if !look && !["mute", "camera", "screen", "admit", "hangup"].contains(&what.as_str()) {
        return Err("not an ask of a call".into());
    }
    let mut running = RUNNING.lock().map_err(|e| e.to_string())?;
    let input = running.as_mut().ok_or("no call runs")?;
    writeln!(input, "{what}").and_then(|_| input.flush()).map_err(|e| e.to_string())
}
