//! What this computer has to call with: microphones, speakers, cameras, and
//! the screens and windows to share. A device goes by its name, which stays
//! the same from one call to the next (its number doesn't: something else
//! gets plugged in); the system's own choice goes by "".

use libwebrtc::desktop_capturer::{DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions};
use nokhwa::utils::CameraIndex;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    /// what picks it; "" for the system's choice
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shareable {
    pub id: u64,
    /// its window's title; screens often have none
    pub title: String,
}

/// What of ours is shared: a screen or a window, by its number; none where
/// the system's own picker asks which.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Share {
    Screen(Option<u64>),
    Window(Option<u64>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    pub microphones: Vec<Device>,
    pub speakers: Vec<Device>,
    pub cameras: Vec<Device>,
    /// the ones in use (ids)
    pub microphone: String,
    pub speaker: String,
    pub camera: String,
    /// the system asks which screen or window, so there are no lists of them
    pub picker: bool,
    pub screens: Vec<Shareable>,
    pub windows: Vec<Shareable>,
}

/// Names as devices, in the same order: two of the same name are told apart
/// by a number. `audio`: a first one called "default" is the system's choice.
pub(crate) fn listed(names: impl IntoIterator<Item = String>, audio: bool) -> Vec<Device> {
    let mut out: Vec<Device> = Vec::new();
    for (n, name) in names.into_iter().enumerate() {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if audio && n == 0 && name.get(..7).is_some_and(|d| d.eq_ignore_ascii_case("default")) {
            // "default: Headphones" (Linux), "default (Headphones)" (macOS)
            let rest = name[7..].trim_start_matches([':', ' ']);
            let rest = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')).unwrap_or(rest);
            out.push(Device { id: String::new(), name: rest.to_string() });
            continue;
        }
        let mut id = name.clone();
        let mut same = 1;
        while out.iter().any(|d| d.id == id) {
            same += 1;
            id = format!("{name} ({same})");
        }
        out.push(Device { name: id.clone(), id });
    }
    out
}

/// The cameras, and how to open each. On Linux a webcam is several devices of
/// one name: only those that give pictures in colour (not its metadata, nor
/// the infrared one that knows faces).
pub(crate) fn cameras() -> Vec<(Device, CameraIndex)> {
    let mut found = nokhwa::native_api_backend().and_then(|b| nokhwa::query(b).ok()).unwrap_or_default();
    #[cfg(target_os = "linux")]
    {
        found.retain(|c| c.index().as_index().is_ok_and(gives_colour));
        found.sort_by_key(|c| c.index().as_index().unwrap_or(u32::MAX));
    }
    let devices = listed(found.iter().map(|c| c.human_name()), false);
    devices.into_iter().zip(found.iter().map(|c| c.index().clone())).collect()
}

#[cfg(target_os = "linux")]
fn gives_colour(index: u32) -> bool {
    use v4l::video::Capture;
    let Ok(device) = v4l::Device::new(index as usize) else { return false };
    let captures = device.query_caps().is_ok_and(|c| c.capabilities.contains(v4l::capability::Flags::VIDEO_CAPTURE));
    captures && device.enum_formats().is_ok_and(|f| f.iter().any(|f| !matches!(&f.fourcc.repr, b"GREY" | b"Y10 " | b"Y16 ")))
}

/// The screens and the windows to share; none where the system's picker
/// asks (then true). On a thread that may wait.
pub(crate) fn shareable() -> (bool, Vec<Shareable>, Vec<Shareable>) {
    let of = |kind| {
        let capturer = DesktopCapturer::new(DesktopCapturerOptions::new(kind))?;
        if capturer.has_delegated_picker() {
            return None;
        }
        Some(capturer.get_source_list().into_iter().map(|s| Shareable { id: s.id(), title: s.title().trim().to_string() }).collect::<Vec<_>>())
    };
    match of(DesktopCaptureSourceType::Screen) {
        None => (true, Vec::new(), Vec::new()),
        Some(screens) => {
            let mut windows = of(DesktopCaptureSourceType::Window).unwrap_or_default();
            windows.retain(|w| !w.title.is_empty());
            (false, screens, windows)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Neither opens a picker nor waits for one.
    #[test]
    fn the_screens_are_listed_or_the_system_asks() {
        let (picker, screens, windows) = shareable();
        println!("picker {picker}, {} screens, {} windows", screens.len(), windows.len());
        assert!(!picker || (screens.is_empty() && windows.is_empty()));
    }

    #[test]
    fn devices_go_by_name_and_the_default_by_none() {
        let ids = |names: &[&str], audio| listed(names.iter().map(|n| n.to_string()), audio).into_iter().map(|d| (d.id, d.name)).collect::<Vec<_>>();
        let of = |id: &str, name: &str| (id.to_string(), name.to_string());
        assert_eq!(ids(&["default: Headphones", "Headphones", "HDMI", "HDMI "], true), [of("", "Headphones"), of("Headphones", "Headphones"), of("HDMI", "HDMI"), of("HDMI (2)", "HDMI (2)")]);
        assert_eq!(ids(&["Default (Speakers)"], true), [of("", "Speakers")]);
        assert_eq!(ids(&["default"], true), [of("", "")]);
        // a camera, or a Windows speaker: the first is one like the others
        assert_eq!(ids(&["Webcam", "Webcam"], false), [of("Webcam", "Webcam"), of("Webcam (2)", "Webcam (2)")]);
    }
}
