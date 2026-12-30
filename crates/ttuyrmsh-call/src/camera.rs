//! Our webcam, while a call sends it: a thread of its own reads the
//! camera (blocking reads) and hands each picture to WebRTC as I420. It
//! asks for 640x480 near 30 a second, YUYV if the camera has it (no
//! decoding), and takes what it can get: NV12 as it is, anything else
//! through nokhwa's RGB decoder.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use libwebrtc::native::yuv_helper::{nv12_to_i420, yuy2_to_i420};
use libwebrtc::video_frame::native::VideoFrameBufferExt;
use libwebrtc::video_frame::{I420Buffer, VideoFrame, VideoRotation};
use libwebrtc::video_source::native::NativeVideoSource;
use nokhwa::Camera;
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution};

/// The size we ask for.
pub const WANT: (u32, u32) = (640, 480);

/// How long a camera may give nothing before it is taken as stopped.
const SILENT: Duration = Duration::from_secs(10);

/// When the camera last gave a picture: one unplugged, or taken by another
/// program, gives no more, and may block its reader for good.
#[derive(Clone)]
pub struct Pulse(Instant, Arc<AtomicU64>);

impl Default for Pulse {
    fn default() -> Self {
        Pulse(Instant::now(), Arc::default())
    }
}

impl Pulse {
    fn beat(&self) {
        self.1.store(self.0.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.stopped_at(self.0.elapsed())
    }

    fn stopped_at(&self, now: Duration) -> bool {
        now.saturating_sub(Duration::from_millis(self.1.load(Ordering::Relaxed))) > SILENT
    }
}

/// Opens the camera and feeds `source` from it on a thread of its own
/// (a camera stays on the thread that opened it) until `running` goes
/// off; the size it gives, or why it would not open.
pub fn start(device: Option<String>, source: NativeVideoSource, running: Arc<AtomicBool>, pulse: Pulse, covered: Arc<AtomicBool>, pictures: Option<Arc<crate::media::video::Pictures>>) -> Result<(u32, u32)> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new().name("camera".into()).spawn(move || match open(device.as_deref()) {
        Ok((camera, w, h)) => {
            let _ = tx.send(Ok((w, h)));
            pulse.beat();
            pump(camera, source, running, pulse, covered, pictures);
        }
        Err(e) => {
            let _ = tx.send(Err(e));
        }
    })?;
    rx.recv().map_err(|_| anyhow!("the camera: its thread died"))?
}

/// Opens the camera (`device`: its name, its number, or its path on Linux;
/// none, or one that isn't here: the first) and returns the size it gives.
pub fn open(device: Option<&str>) -> Result<(Camera, u32, u32)> {
    let index = match device {
        Some(d) if d.starts_with('/') => CameraIndex::String(d.to_string()),
        Some(d) if d.parse::<u32>().is_ok() => CameraIndex::Index(d.parse()?),
        _ => {
            let cameras = crate::devices::cameras();
            let named = cameras.iter().find(|(c, _)| Some(c.id.as_str()) == device).or(cameras.first());
            named.map_or(CameraIndex::Index(0), |(_, index)| index.clone())
        }
    };
    let want = CameraFormat::new(Resolution::new(WANT.0, WANT.1), FrameFormat::YUYV, 30);
    let mut camera = Camera::new(index, RequestedFormat::new::<RgbFormat>(RequestedFormatType::Closest(want))).map_err(|e| anyhow!("the camera: {e}"))?;
    camera.open_stream().map_err(|e| anyhow!("the camera: {e}"))?;
    let r = camera.resolution();
    Ok((camera, r.width(), r.height()))
}

/// Reads `camera` into `source` until `running` goes off; what it sees goes
/// nowhere while `covered` (a clip is in its place).
pub fn pump(mut camera: Camera, source: NativeVideoSource, running: Arc<AtomicBool>, pulse: Pulse, covered: Arc<AtomicBool>, pictures: Option<Arc<crate::media::video::Pictures>>) {
    let started = Instant::now();
    let mut failures = 0u32;
    while running.load(Ordering::Relaxed) {
        let frame = match camera.frame() {
            Ok(f) => {
                failures = 0;
                pulse.beat();
                f
            }
            Err(_) => {
                failures += 1;
                if failures > 100 {
                    break; // gone (unplugged, taken)
                }
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
        };
        if covered.load(Ordering::Relaxed) {
            continue;
        }
        let r = frame.resolution();
        let (w, h) = (r.width() & !1, r.height() & !1);
        if w < 2 || h < 2 {
            continue;
        }
        let Some(buffer) = to_i420(frame.source_frame_format(), frame.buffer(), w, h).or_else(|| {
            let rgb = frame.decode_image::<RgbFormat>().ok()?;
            Some(rgb_to_i420(rgb.as_raw(), rgb.width() & !1, rgb.height() & !1, rgb.width()))
        }) else {
            continue;
        };
        if let Some(p) = &pictures {
            p.offer("me", || buffer.to_i420());
        }
        let frame = VideoFrame { rotation: VideoRotation::VideoRotation0, timestamp_us: started.elapsed().as_micros() as i64, frame_metadata: None, buffer };
        source.capture_frame(&frame);
    }
    let _ = camera.stop_stream();
}

fn to_i420(format: FrameFormat, data: &[u8], w: u32, h: u32) -> Option<I420Buffer> {
    let mut out = I420Buffer::new(w, h);
    let (sy, su, sv) = out.strides();
    let (y, u, v) = out.data_mut();
    match format {
        FrameFormat::YUYV if data.len() >= (w * h * 2) as usize => yuy2_to_i420(data, w * 2, y, sy, u, su, v, sv, w as i32, h as i32),
        FrameFormat::NV12 if data.len() >= (w * h * 3 / 2) as usize => {
            let (luma, chroma) = data.split_at((w * h) as usize);
            nv12_to_i420(luma, w, chroma, w, y, sy, u, su, v, sv, w as i32, h as i32)
        }
        _ => return None,
    }
    Some(out)
}

/// RGB24 (rows of `stride` pixels) to I420, BT.601 studio range.
pub fn rgb_to_i420(rgb: &[u8], w: u32, h: u32, stride: u32) -> I420Buffer {
    let mut out = I420Buffer::new(w, h);
    let (sy, su, sv) = out.strides();
    let (y, u, v) = out.data_mut();
    let px = |x: u32, r: u32| {
        let i = ((r * stride + x) * 3) as usize;
        (rgb[i] as i32, rgb[i + 1] as i32, rgb[i + 2] as i32)
    };
    for r in 0..h {
        for x in 0..w {
            let (cr, cg, cb) = px(x, r);
            y[(r * sy + x) as usize] = (((66 * cr + 129 * cg + 25 * cb + 128) >> 8) + 16).clamp(0, 255) as u8;
        }
    }
    for r in 0..h / 2 {
        for x in 0..w / 2 {
            let (cr, cg, cb) = px(x * 2, r * 2);
            u[(r * su + x) as usize] = (((-38 * cr - 74 * cg + 112 * cb + 128) >> 8) + 128).clamp(0, 255) as u8;
            v[(r * sv + x) as usize] = (((112 * cr - 94 * cg - 18 * cb + 128) >> 8) + 128).clamp(0, 255) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_silent_for_long_has_stopped() {
        let pulse = Pulse::default();
        pulse.1.store(5_000, Ordering::Relaxed);
        assert!(!pulse.stopped_at(Duration::from_secs(14)));
        assert!(pulse.stopped_at(Duration::from_secs(16)));
    }

    #[test]
    fn white_and_black_in_studio_range() {
        let rgb = [255u8, 255, 255, 0, 0, 0, 255, 255, 255, 0, 0, 0];
        let b = rgb_to_i420(&rgb, 2, 2, 2);
        let (y, u, v) = b.data();
        assert_eq!((y[0], y[1]), (235, 16));
        assert_eq!((u[0], v[0]), (128, 128));
    }
}
