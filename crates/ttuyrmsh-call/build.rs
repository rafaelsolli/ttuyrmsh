//! Sharing a screen on Linux goes through the screen-cast portal, which
//! libwebrtc reaches with GLib's D-Bus (gio): the system's libraries.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        for lib in ["gio-2.0", "gobject-2.0", "glib-2.0"] {
            println!("cargo:rustc-link-lib=dylib={lib}");
        }
    }
}
