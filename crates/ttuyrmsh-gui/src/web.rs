//! A small browser window of our own, on the system's webview (Settings >
//! General, off unless turned on): Microsoft's sign-in without Chrome, and
//! your tasks' own pages on Jira and GitHub. Its pages are
//! strangers here: a profile apart from the main window's, no command of
//! ours (`main`, the invoke handler) and none of our pictures (`media:`,
//! which are fetched with your token). The title is always the site's
//! host, never the page's own words: it is the only address bar there is.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::mpsc;
use ttuyrmsh_core::auth::REDIRECT_URI;

use crate::live::err;

const SIGN_IN: &str = "web-login";
const PAGE: &str = "web";
/// Left in the profile when it could not be deleted (Windows keeps open
/// files): the next start does it.
const FORGET: &str = "forget";
#[cfg(target_os = "macos")]
const STORE: [u8; 16] = *b"ttuyrmsh-web-win";

/// The profile was opened since the app started: on Linux its cookies then
/// stay in the webview's own process until the app ends, files or not.
static USED: AtomicBool = AtomicBool::new(false);
/// A page finished loading (for `probe`).
static LOADED: AtomicBool = AtomicBool::new(false);

fn profile() -> Result<PathBuf, String> {
    Ok(ttuyrmsh_core::session::cache_dir().map_err(err)?.join("web-profile"))
}

/// Only the web, encrypted: not our own pages nor schemes (on Windows those
/// are http://….localhost), nor files.
fn allowed(u: &Url) -> bool {
    match u.scheme() {
        "https" => !u.host_str().is_some_and(|h| h == "localhost" || h.ends_with(".localhost")),
        "about" | "blob" => true,
        _ => false,
    }
}

/// The end of a sign-in: Microsoft's blank page, with a code or an error.
fn is_redirect(u: &Url) -> bool {
    let end = Url::parse(REDIRECT_URI).expect("static url");
    u.origin() == end.origin() && u.path() == end.path() && u.query_pairs().any(|(k, _)| k == "code" || k == "error")
}

fn window(h: &AppHandle, label: &str, url: Url, redirect: Option<mpsc::UnboundedSender<Option<String>>>) -> Result<WebviewWindow, String> {
    let dir = profile()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    let (nav, load, signing_in) = (redirect.clone(), redirect, label == SIGN_IN);
    let host = |u: &Url| format!("{} · ttuyrmsh", u.host_str().unwrap_or("…"));
    let title = host(&url);
    let app = h.clone();
    let own = label.to_string();
    USED.store(true, Ordering::Relaxed);
    let blank = url.scheme() == "about";
    let b = WebviewWindowBuilder::new(h, label, WebviewUrl::External(url))
        .visible(!blank)
        .title(title)
        .inner_size(if signing_in { 520.0 } else { 1200.0 }, if signing_in { 680.0 } else { 800.0 })
        .data_directory(dir)
        .on_navigation(move |u| {
            if let Some(tx) = nav.as_ref().filter(|_| is_redirect(u)) {
                // the code goes no further: that page never loads
                let _ = tx.send(Some(u.to_string()));
                return false;
            }
            allowed(u)
        })
        .on_page_load(move |w, p| {
            if let Some(tx) = load.as_ref().filter(|_| is_redirect(p.url())) {
                let _ = tx.send(Some(p.url().to_string()));
            }
            if matches!(p.event(), PageLoadEvent::Started) {
                let _ = w.set_title(&host(p.url()));
            } else {
                LOADED.store(true, Ordering::Relaxed);
            }
        })
        // no windows out of windows: a sign-in goes on in its own, a link
        // out of a task's page opens in your browser
        .on_new_window(move |u, _| {
            if u.scheme() == "https" && allowed(&u) {
                if signing_in {
                    if let Some(w) = app.get_webview_window(&own) {
                        let _ = w.navigate(u);
                    }
                } else {
                    let _ = ttuyrmsh_core::system::open_url(u.as_str());
                }
            }
            NewWindowResponse::Deny
        });
    #[cfg(target_os = "macos")]
    let b = b.data_store_identifier(STORE);
    b.build().map_err(|e| e.to_string())
}

/// Signs in at `url` in a window of ours: the address it ended on, with the
/// code (as `browser::capture_redirect`, which drives a Chrome).
pub async fn capture_redirect(h: &AppHandle, url: &str) -> Result<String, String> {
    if let Some(w) = h.get_webview_window(SIGN_IN) {
        let _ = w.set_focus();
        return Err("the sign-in window is already open".into());
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    let w = window(h, SIGN_IN, Url::parse(url).map_err(|e| e.to_string())?, Some(tx.clone()))?;
    w.on_window_event(move |e| {
        if matches!(e, tauri::WindowEvent::Destroyed) {
            let _ = tx.send(None);
        }
    });
    let end = tokio::time::timeout(Duration::from_secs(600), rx.recv()).await;
    let _ = w.destroy();
    match end {
        Ok(Some(Some(url))) => Ok(url),
        Ok(_) => Err("the window was closed before the sign-in finished".into()),
        Err(_) => Err("timed out waiting for the sign-in to finish".into()),
    }
}

/// A task's page, or its list's, in a window of ours: one window, which goes
/// from page to page. Each site asks for its sign-in once, there.
#[tauri::command]
pub async fn web_open(h: AppHandle, url: String) -> Result<(), String> {
    let url = Url::parse(&url).map_err(|e| e.to_string())?;
    if url.scheme() != "https" || !allowed(&url) {
        return Err("refused".into());
    }
    if let Some(w) = h.get_webview_window(PAGE) {
        w.navigate(url).map_err(|e| e.to_string())?;
        let _ = w.unminimize();
        let _ = w.show();
        return w.set_focus().map_err(|e| e.to_string());
    }
    window(&h, PAGE, url, None).map(drop)
}

/// Turned off, or signed out: its windows close and its cookies go.
#[tauri::command]
pub async fn web_forget(h: AppHandle) -> Result<(), String> {
    let open = USED.load(Ordering::Relaxed);
    // on a Mac the store is deleted whole, below (an old one, without stores
    // apart, would clear the main window's settings here)
    if open && !cfg!(target_os = "macos") {
        let w = match h.get_webview_window(PAGE).or_else(|| h.get_webview_window(SIGN_IN)) {
            Some(w) => w,
            None => window(&h, PAGE, Url::parse("about:blank").expect("static url"), None)?,
        };
        let _ = w.hide();
        w.clear_all_browsing_data().map_err(|e| e.to_string())?;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    for label in [SIGN_IN, PAGE] {
        if let Some(w) = h.get_webview_window(label) {
            let _ = w.destroy();
        }
    }
    if open {
        // the webview's processes let go of the files
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    #[cfg(target_os = "macos")]
    let _ = h.remove_data_store(STORE).await;
    let dir = profile()?;
    if dir.exists() && std::fs::remove_dir_all(&dir).is_err() {
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(FORGET), "")).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Before any window: a profile nobody is signed in for (also after
/// `ttuyrmsh logout`), or that could not be deleted, goes now.
pub fn at_start(signed_in: bool) {
    let Ok(dir) = profile() else { return };
    if dir.exists() && (!signed_in || dir.join(FORGET).exists()) {
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            eprintln!("ttuyrmsh-gui: the web window's profile stays: {e}");
        }
    }
}

/// For checking without anyone's password (TTUYRMSH_GUI_WEB_PROBE): a
/// sign-in asked not to show itself comes straight back with an error, the
/// same way as a code would ("back"); "page" only opens it, to weigh it;
/// "forget" counts its cookies before and after `web_forget`; an address
/// opens as a task's page does, and says how long it took to load.
pub fn probe(h: AppHandle, what: String) {
    tauri::async_runtime::spawn(async move {
        if what.starts_with("https://") {
            let (from, opened) = (std::time::Instant::now(), web_open(h.clone(), what).await);
            eprintln!("ttuyrmsh-gui: web probe: opened {opened:?}");
            while from.elapsed() < Duration::from_secs(60) {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if LOADED.load(Ordering::Relaxed) {
                    eprintln!("ttuyrmsh-gui: web probe: loaded in {} ms", from.elapsed().as_millis());
                    return;
                }
            }
            eprintln!("ttuyrmsh-gui: web probe: not loaded in 60 s");
            return;
        }
        let mut url = ttuyrmsh_core::auth::authorize_url("organizations", &ttuyrmsh_core::auth::Pkce::new());
        if what == "back" {
            url = url.replace("prompt=select_account", "prompt=none");
        }
        if what == "forget" {
            let count = |url: String| {
                let h = h.clone();
                async move {
                    let w = window(&h, PAGE, Url::parse(&url).map_err(|e| e.to_string())?, None)?;
                    tokio::time::sleep(Duration::from_secs(6)).await;
                    w.cookies().map(|c| c.len()).map_err(|e| e.to_string())
                }
            };
            let before = count(url).await;
            let forgot = web_forget(h.clone()).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let after = count("about:blank".into()).await;
            eprintln!("ttuyrmsh-gui: web probe: cookies {before:?}, forget {forgot:?}, then {after:?}");
            return;
        }
        let said = match capture_redirect(&h, &url).await {
            Ok(u) => Url::parse(&u).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "error").map(|(_, v)| format!("came back: {v}"))).unwrap_or_else(|| "came back".into()),
            Err(e) => e,
        };
        eprintln!("ttuyrmsh-gui: web probe: {said}");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_microsofts_blank_page_ends_a_sign_in() {
        let is = |u: &str| is_redirect(&Url::parse(u).unwrap());
        assert!(is(&format!("{REDIRECT_URI}?code=abc&state=1")));
        assert!(is(&format!("{REDIRECT_URI}?error=access_denied")));
        assert!(!is(REDIRECT_URI));
        assert!(!is("https://login.microsoftonline.com/common/oauth2/nativeclientx?code=a"));
        assert!(!is("https://example.com/common/oauth2/nativeclient?code=a"));
        assert!(!is(&format!("https://example.com/?u={REDIRECT_URI}?code=a")));
    }

    #[test]
    fn strangers_stay_on_the_web() {
        let ok = |u: &str| allowed(&Url::parse(u).unwrap());
        assert!(ok("https://login.microsoftonline.com/x") && ok("about:blank"));
        for u in ["tauri://localhost/", "media://localhost/x", "http://tauri.localhost/", "https://media.localhost/x", "file:///etc/passwd", "http://example.com/"] {
            assert!(!ok(u), "{u}");
        }
    }
}
