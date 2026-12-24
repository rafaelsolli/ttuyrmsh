//! New versions: looked for once a day, shown as a button in the top bar
//! and in Settings › About; installed when you say (`ttuyrmsh_core::update`).

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Emitter};
use ttuyrmsh_core::update::{self, Ask, Done, Status};

use crate::live::err;

static BUSY: AtomicBool = AtomicBool::new(false);

pub fn start(h: AppHandle) {
    tauri::async_runtime::spawn(update::watch(move |s| {
        let _ = h.emit("update", s);
    }));
}

#[tauri::command]
pub async fn update_status() -> Status {
    update::status()
}

#[tauri::command]
pub async fn update_check() -> Result<Status, String> {
    update::check().await.map_err(err)
}

#[tauri::command]
pub fn update_auto(on: bool) -> Result<(), String> {
    update::set_auto(on).map_err(err)
}

/// Downloads and installs the new version, saying how far it is
/// ("update_progress", 0 to 100). On Windows the installer closes this
/// window and opens the new one.
#[tauri::command]
pub async fn update_install(h: AppHandle) -> Result<(), String> {
    let r = update::status().new.ok_or("no new version")?;
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("already updating".into());
    }
    let to = h.clone();
    let res = update::install(&r, Ask::Desktop, true, move |p| {
        let _ = to.emit("update_progress", p);
    })
    .await;
    BUSY.store(false, Ordering::SeqCst);
    if res.map_err(err)? == Done::CloseNow {
        h.exit(0);
    }
    Ok(())
}

/// The window closed and opened again, now the new version.
#[tauri::command]
pub fn update_reopen(h: AppHandle) {
    h.request_restart();
}
