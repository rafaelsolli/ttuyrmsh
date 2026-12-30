//! The call's own window: the page opens it (`window.open`, call.js) and
//! moves the call's pane there, so it is the same page still, with one more
//! window; it has no commands of its own. It stays over every other window.
//! On Wayland no program may ask for that, but one that comes through
//! XWayland may: this window alone goes there, the main one stays as it is.

use tauri::webview::{NewWindowFeatures, NewWindowResponse};
use tauri::{AppHandle, Emitter, Manager, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent, Wry};

pub const LABEL: &str = "call";

/// The app's own pages.
pub fn ours(u: &Url) -> bool {
    matches!(u.scheme(), "tauri") || u.host_str() == Some("tauri.localhost")
}

/// The main page asks for a window: only the call's, and one.
pub fn asked(h: &AppHandle, u: &Url, features: NewWindowFeatures) -> NewWindowResponse<Wry> {
    if !ours(u) || u.path() != "/call.html" || h.get_webview_window(LABEL).is_some() {
        return NewWindowResponse::Deny;
    }
    let b = WebviewWindowBuilder::new(h, LABEL, WebviewUrl::External(Url::parse("about:blank").expect("static url")))
        .window_features(features)
        .title("ttuyrmsh")
        .inner_size(480.0, 420.0)
        .min_inner_size(280.0, 220.0)
        .always_on_top(true)
        // on Linux it is shown below, once it is where it can stay on top
        .visible(!cfg!(target_os = "linux"))
        .on_navigation(|u| ours(u) || u.as_str() == "about:blank")
        .on_document_title_changed(|w, title| {
            let _ = w.set_title(&title);
        });
    let w = match b.build() {
        Ok(w) => w,
        Err(e) => {
            eprintln!("ttuyrmsh-gui: the call's window: {e}");
            return NewWindowResponse::Deny;
        }
    };
    // closing it is not leaving the call: the page takes the pane back
    // first, then asks for `call_window_close`
    let app = h.clone();
    w.on_window_event(move |e| {
        if let WindowEvent::CloseRequested { api, .. } = e {
            api.prevent_close();
            let _ = app.emit_to("main", "call-dock", ());
        }
    });
    #[cfg(target_os = "linux")]
    {
        on_top(&w);
        let _ = w.show();
    }
    NewWindowResponse::Create { window: w }
}

#[cfg(target_os = "linux")]
fn on_top(w: &tauri::WebviewWindow) {
    use gtk::prelude::*;
    thread_local! {
        // opened once, and kept: GTK 3 doesn't close one well
        static X11: std::cell::OnceCell<Option<gtk::gdk::Display>> = const { std::cell::OnceCell::new() };
    }
    let Ok(win) = w.gtk_window() else { return };
    if WidgetExt::display(&win).backend().is_wayland() {
        // none (no XWayland): a plain window, "Always on Top" is in its menu
        let x11 = X11.with(|x| x.get_or_init(|| gtk::gdk::DisplayManager::get().open_display(&std::env::var("DISPLAY").ok()?)).clone());
        if let Some(d) = x11 {
            win.set_screen(&d.default_screen());
        }
    }
    win.set_keep_above(true);
}

#[tauri::command]
pub fn call_window_close(h: AppHandle) {
    if let Some(w) = h.get_webview_window(LABEL) {
        let _ = w.destroy();
    }
}
