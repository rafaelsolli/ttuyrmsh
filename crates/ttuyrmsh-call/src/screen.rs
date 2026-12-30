//! Our screen, shared: libwebrtc's desktop capturer on a thread of its
//! own. On Wayland the system's own picker (the screen-cast portal) asks
//! which screen or window, and nothing is read before you choose; where
//! there is no picker (X11, Windows) the one asked for goes, or the first screen. Pictures go to
//! WebRTC as I420, 1080p at most, about 10 a second.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use libwebrtc::desktop_capturer::{CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions, PortalPickerEvent};
use libwebrtc::native::yuv_helper::argb_to_i420;
use libwebrtc::video_frame::native::VideoFrameBufferExt;
use libwebrtc::video_frame::{I420Buffer, VideoFrame, VideoRotation};
use libwebrtc::video_source::native::NativeVideoSource;

use crate::devices::Share;
use crate::media::video::Pictures;

const FPS: u32 = 10;
const MAX_WIDTH: u32 = 1920;

/// Starts sharing `what` into `source` until `running` goes off; returns once a
/// screen was chosen (or why not: the picker cancelled, no capturer).
/// `ended` is set when the share stops by itself (the source went away,
/// or the system's own "stop sharing").
pub fn start(what: Share, source: NativeVideoSource, running: Arc<AtomicBool>, ended: Arc<AtomicBool>, pictures: Option<Arc<Pictures>>) -> Result<()> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<()>>(4);
    std::thread::Builder::new().name("screen".into()).spawn(move || {
        libwebrtc::desktop_capturer::ensure_shared_glib_loop();
        crate::devices::keep_com();
        let (kind, id) = match what {
            Share::Screen(id) => (DesktopCaptureSourceType::Screen, id),
            Share::Window(id) => (DesktopCaptureSourceType::Window, id),
        };
        let mut options = DesktopCapturerOptions::new(kind);
        options.set_include_cursor(true);
        let Some(mut capturer) = DesktopCapturer::new(options) else {
            let _ = tx.send(Err(anyhow!("no screen capture here")));
            return;
        };
        capturer.set_max_frame_rate(FPS);
        let delegated = capturer.has_delegated_picker();
        let chosen = Arc::new(AtomicBool::new(!delegated));
        let gate = chosen.clone();
        let started = Instant::now();
        let stop = ended.clone();
        let pics = pictures.clone();
        let feed = source.clone();
        let first = if delegated { None } else { capturer.get_source_list().into_iter().find(|s| id.is_none_or(|id| s.id() == id)) };
        if !delegated && first.is_none() {
            let _ = tx.send(Err(anyhow!(if id.is_some() { "it is no longer there" } else { "no screen to share" })));
            return;
        }
        capturer.start_capture(first, move |result| {
            if !gate.load(Ordering::SeqCst) {
                return;
            }
            match result {
                Ok(frame) => {
                    let (w, h) = (frame.width() as u32 & !1, frame.height() as u32 & !1);
                    if w < 2 || h < 2 || frame.data().len() < (frame.stride() * h) as usize {
                        return;
                    }
                    let mut buf = I420Buffer::new(w, h);
                    let (sy, su, sv) = buf.strides();
                    let (y, u, v) = buf.data_mut();
                    argb_to_i420(frame.data(), frame.stride(), y, sy, u, su, v, sv, w as i32, h as i32);
                    if w > MAX_WIDTH {
                        buf = buf.scale(MAX_WIDTH as i32, ((h * MAX_WIDTH / w) & !1) as i32);
                    }
                    if let Some(p) = &pics {
                        p.offer("screen", || buf.to_i420());
                    }
                    let frame = VideoFrame { rotation: VideoRotation::VideoRotation0, timestamp_us: started.elapsed().as_micros() as i64, frame_metadata: None, buffer: buf };
                    feed.capture_frame(&frame);
                }
                Err(CaptureError::Temporary) => {}
                Err(CaptureError::SourceGone | CaptureError::StoppedByUser | CaptureError::Permanent | CaptureError::Interrupted) => stop.store(true, Ordering::SeqCst),
                Err(_) => {}
            }
        });
        if delegated {
            let picked = tx.clone();
            let (open, gave_up) = (chosen.clone(), ended.clone());
            capturer.watch_picker(move |event| {
                let answer = match event {
                    PortalPickerEvent::Selected => Ok(()),
                    PortalPickerEvent::Cancelled => Err(anyhow!("cancelled")),
                    PortalPickerEvent::Failed => Err(anyhow!("the system's screen picker failed")),
                };
                if answer.is_ok() { open.store(true, Ordering::SeqCst) } else { gave_up.store(true, Ordering::SeqCst) }
                let _ = picked.send(answer);
            });
            capturer.ensure_picker_visible();
            // wait here for the choice; the frames' gate opens with it (the
            // portal's loop runs on GLib's thread, frames come after a capture_frame)
            loop {
                capturer.capture_frame();
                if !running.load(Ordering::Relaxed) || ended.load(Ordering::SeqCst) {
                    return;
                }
                if chosen.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        } else {
            let _ = tx.send(Ok(()));
        }
        while running.load(Ordering::Relaxed) && !ended.load(Ordering::SeqCst) {
            capturer.capture_frame();
            std::thread::sleep(Duration::from_millis(1000 / FPS as u64));
        }
    })?;
    // the picker's answer (or the first screen's): opens the gate above
    match rx.recv_timeout(Duration::from_secs(180)) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e),
        Err(_) => bail!("no answer from the screen picker"),
    }
}
