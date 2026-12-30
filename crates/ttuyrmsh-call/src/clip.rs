//! For a while, something of ours in the camera's place (a picture, a GIF,
//! a film) or in the microphone's (a sound). Files the user chose before:
//! pictures and GIFs as they are, a film as JPEGs with their times (the
//! window makes it, which can open any video), a sound as 48 kHz mono WAV.

use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use image::{AnimationDecoder, ImageDecoder, RgbaImage};
use libwebrtc::audio_frame::AudioFrame;
use libwebrtc::audio_source::native::NativeAudioSource;
use libwebrtc::video_frame::native::VideoFrameBufferExt;
use libwebrtc::video_frame::{I420Buffer, VideoFrame, VideoRotation};
use libwebrtc::video_source::native::NativeVideoSource;

use crate::camera::rgb_to_i420;
use crate::media::video::Pictures;

/// A film's first bytes; then, for each picture: its time in ms and its
/// length (both u32, little endian), and the JPEG.
pub const FILM: &[u8; 8] = b"TTFILM1\n";
/// How long a picture stays, and a GIF goes round.
const STAY: Duration = Duration::from_secs(10);
/// The longest film or sound.
const LONGEST: Duration = Duration::from_secs(60);
/// The same picture again this often: WebRTC only answers an ask for a whole
/// one when a picture comes.
const AGAIN: Duration = Duration::from_millis(100);
const STILL: (u32, u32) = (1280, 720);
const MOVING: (u32, u32) = (640, 360);
pub const RATE: u32 = 48_000;

/// What to do once it ends by itself.
pub type Ended = Box<dyn FnOnce() + Send>;

enum Kind {
    Still(I420Buffer),
    Gif(Vec<u8>),
    Film(BufReader<std::fs::File>),
}

pub struct Picture {
    kind: Kind,
    pub size: (u32, u32),
}

/// `img` whole inside `w`x`h`, black around it.
fn fit(img: &RgbaImage, (w, h): (u32, u32)) -> I420Buffer {
    let by = (w as f64 / img.width().max(1) as f64).min(h as f64 / img.height().max(1) as f64);
    let (iw, ih) = (((img.width() as f64 * by).round() as u32).clamp(1, w), ((img.height() as f64 * by).round() as u32).clamp(1, h));
    let small = image::imageops::resize(img, iw, ih, image::imageops::FilterType::Triangle);
    let (left, top) = ((w - iw) / 2, (h - ih) / 2);
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for (x, y, p) in small.enumerate_pixels() {
        let at = (((y + top) * w + x + left) * 3) as usize;
        let a = p[3] as u32;
        for c in 0..3 {
            rgb[at + c] = (p[c] as u32 * a / 255) as u8;
        }
    }
    rgb_to_i420(&rgb, w, h, w)
}

fn limits() -> image::Limits {
    let mut l = image::Limits::default();
    (l.max_image_width, l.max_image_height) = (Some(12_000), Some(12_000));
    l
}

/// Opens it: what isn't a picture we know is refused before anything changes.
pub fn picture(path: &Path) -> Result<Picture> {
    let mut file = BufReader::new(std::fs::File::open(path).context("the picture")?);
    let mut head = [0u8; 8];
    let n = file.read(&mut head)?;
    if &head[..n] == FILM {
        return Ok(Picture { kind: Kind::Film(file), size: MOVING });
    }
    let bytes = std::fs::read(path)?;
    if bytes.starts_with(b"GIF8") {
        gif(&bytes)?.next().ok_or_else(|| anyhow!("an empty GIF"))??;
        return Ok(Picture { kind: Kind::Gif(bytes), size: MOVING });
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format()?;
    reader.limits(limits());
    let mut decoder = reader.into_decoder().map_err(|e| anyhow!("not a picture we can open: {e}"))?;
    let turned = decoder.orientation()?;
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(turned);
    Ok(Picture { kind: Kind::Still(fit(&img.to_rgba8(), STILL)), size: STILL })
}

fn gif(bytes: &[u8]) -> Result<image::Frames<'_>> {
    let mut d = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))?;
    d.set_limits(limits())?;
    Ok(d.into_frames())
}

/// The film's next picture and its time; none at its end.
fn next_in_film(file: &mut impl Read) -> Result<Option<(Duration, I420Buffer)>> {
    let mut n = [0u8; 8];
    if file.read_exact(&mut n).is_err() {
        return Ok(None);
    }
    let at = u32::from_le_bytes([n[0], n[1], n[2], n[3]]);
    let len = u32::from_le_bytes([n[4], n[5], n[6], n[7]]);
    if len > 4_000_000 {
        bail!("a broken film");
    }
    let mut jpeg = vec![0; len as usize];
    file.read_exact(&mut jpeg)?;
    let img = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)?;
    Ok(Some((Duration::from_millis(at as u64), fit(&img.to_rgba8(), MOVING))))
}

struct Screen {
    source: NativeVideoSource,
    running: Arc<AtomicBool>,
    pictures: Option<Arc<Pictures>>,
    started: Instant,
}

impl Screen {
    /// Shows `buffer` until `until` (from the start); false: told to stop.
    fn hold(&self, buffer: I420Buffer, until: Duration) -> bool {
        let mut frame = VideoFrame { rotation: VideoRotation::VideoRotation0, timestamp_us: 0, frame_metadata: None, buffer };
        loop {
            if !self.running.load(Ordering::Relaxed) {
                return false;
            }
            let now = self.started.elapsed();
            frame.timestamp_us = now.as_micros() as i64;
            self.source.capture_frame(&frame);
            if let Some(p) = &self.pictures {
                p.offer("me", || frame.buffer.to_i420());
            }
            let left = until.saturating_sub(self.started.elapsed());
            if left.is_zero() {
                return true;
            }
            std::thread::sleep(left.min(AGAIN));
        }
    }
}

/// Feeds `source` with it, on a thread of its own, until it ends (`ended`)
/// or `running` goes off.
pub fn show(picture: Picture, source: NativeVideoSource, running: Arc<AtomicBool>, pictures: Option<Arc<Pictures>>, ended: Ended) -> Result<()> {
    std::thread::Builder::new().name("clip".into()).spawn(move || {
        let screen = Screen { source, running, pictures, started: Instant::now() };
        // a part that can't be read ends it there
        if play_picture(picture.kind, &screen).unwrap_or(true) {
            ended();
        }
    })?;
    Ok(())
}

fn play_picture(kind: Kind, screen: &Screen) -> Result<bool> {
    match kind {
        Kind::Still(buffer) => Ok(screen.hold(buffer, STAY)),
        Kind::Gif(bytes) => {
            let mut until = Duration::ZERO;
            // whole rounds, the last one begun before its time is up
            while until < STAY {
                let round = until;
                for frame in gif(&bytes)? {
                    let frame = frame?;
                    let delay = Duration::from(frame.delay());
                    // browsers' rule: what asks for no wait gets a tenth
                    until += if delay < Duration::from_millis(20) { Duration::from_millis(100) } else { delay };
                    if until > LONGEST {
                        return Ok(true);
                    }
                    // late already: this one isn't seen
                    if until < screen.started.elapsed() {
                        continue;
                    }
                    if !screen.hold(fit(frame.buffer(), MOVING), until) {
                        return Ok(false);
                    }
                }
                if until == round {
                    break;
                }
            }
            Ok(true)
        }
        Kind::Film(mut file) => {
            let mut now = next_in_film(&mut file)?;
            while let Some((at, buffer)) = now {
                now = next_in_film(&mut file)?;
                let until = now.as_ref().map_or(at + AGAIN, |(t, _)| *t);
                if until > LONGEST {
                    break;
                }
                if !screen.hold(buffer, until) {
                    return Ok(false);
                }
            }
            Ok(true)
        }
    }
}

/// A sound's samples: 48 kHz, mono, 16 bits, as the window writes them.
pub fn sound(path: &Path) -> Result<Vec<i16>> {
    let b = std::fs::read(path).context("the sound")?;
    let int = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    // PCM (1), one channel; the rate; 16 bits
    if b.len() < 44 || &b[..4] != b"RIFF" || &b[36..40] != b"data" || int(20) != 0x0001_0001 || int(24) != RATE || int(32) >> 16 != 16 {
        bail!("not a sound we can play");
    }
    let most = (LONGEST.as_secs() as usize) * RATE as usize;
    Ok(b[44..].chunks_exact(2).take(most).map(|s| i16::from_le_bytes([s[0], s[1]])).collect())
}

/// Feeds `source` with it in frames of 10 ms, until its end or `running`
/// goes off.
pub async fn play(samples: Vec<i16>, source: NativeAudioSource, running: Arc<AtomicBool>, ended: Ended) {
    let per = RATE as usize / 100;
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    // a quiet tail: the last words are still on their way
    let tail = std::iter::repeat_n(vec![0i16; per], 20);
    let parts = samples.chunks(per).map(|c| {
        let mut c = c.to_vec();
        c.resize(per, 0);
        c
    });
    for data in parts.chain(tail) {
        tick.tick().await;
        if !running.load(Ordering::Relaxed) {
            return;
        }
        let frame = AudioFrame { data: data.into(), sample_rate: RATE, num_channels: 1, samples_per_channel: per as u32 };
        let _ = source.capture_frame(&frame).await;
    }
    ended();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("ttuyrmsh-clip-{}-{name}", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn a_tall_picture_fits_with_black_beside() {
        let b = fit(&RgbaImage::from_pixel(10, 20, image::Rgba([255, 255, 255, 255])), (640, 360));
        let (y, _, _) = b.data();
        let row = 180 * b.strides().0 as usize;
        assert_eq!((y[row + 10], y[row + 320], y[row + 630]), (16, 235, 16));
    }

    #[test]
    fn a_film_gives_its_pictures_in_order() {
        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(64, 36, image::Rgb([200, 10, 10])).write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        let mut film = FILM.to_vec();
        for at in [0u32, 66] {
            film.extend(at.to_le_bytes());
            film.extend((jpeg.len() as u32).to_le_bytes());
            film.extend(&jpeg);
        }
        let path = kept("a.film", &film);
        let Kind::Film(mut f) = picture(&path).unwrap().kind else { panic!("not a film") };
        std::fs::remove_file(path).unwrap();
        assert_eq!(next_in_film(&mut f).unwrap().unwrap().0, Duration::ZERO);
        assert_eq!(next_in_film(&mut f).unwrap().unwrap().0, Duration::from_millis(66));
        assert!(next_in_film(&mut f).unwrap().is_none());
    }

    #[test]
    fn what_is_no_picture_or_sound_is_refused() {
        let path = kept("no", b"just some words, and quite a few more of them than a header has");
        assert!(picture(&path).is_err());
        assert!(sound(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_sound_is_read() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        wav.extend(RATE.to_le_bytes());
        wav.extend((RATE * 2).to_le_bytes());
        wav.extend([2, 0, 16, 0]);
        wav.extend(b"data\x04\0\0\0");
        wav.extend([1, 0, 255, 255]);
        let path = kept("a.wav", &wav);
        assert_eq!(sound(&path).unwrap(), [1, -1]);
        std::fs::remove_file(path).unwrap();
    }
}
