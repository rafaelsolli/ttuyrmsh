//! What can go in the camera's or the microphone's place during a call:
//! files of the user's, copied to a folder of ours (`clips/camera`,
//! `clips/sound`). Pictures and GIFs stay as they are; videos and sounds
//! come from the page already made into what the call plays (its clip.rs):
//! a `.film` with its sound in a `.wav` beside it, a `.wav`.

use std::io::Write;
use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

const MOST: usize = 100 * 1024 * 1024;
const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "film"];

fn dir(kind: &str) -> Result<PathBuf, String> {
    if !["camera", "sound"].contains(&kind) {
        return Err("not a kind of clip".into());
    }
    Ok(ttuyrmsh_core::session::config_dir().map_err(|e| e.to_string())?.join("clips").join(kind))
}

fn ours(kind: &str, ext: &str) -> bool {
    if kind == "sound" { ext == "wav" } else { PICTURES.contains(&ext) }
}

/// One of ours by its file name, and nothing outside the folder.
fn file(kind: &str, name: &str) -> Result<PathBuf, String> {
    let plain = !name.starts_with('.') && !name.contains(['/', '\\', ':', '\n', '\r']);
    let path = dir(kind)?.join(name);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    if plain && ours(kind, ext) && path.is_file() { Ok(path) } else { Err("that clip is gone".into()) }
}

/// A name for the disk from the file's own.
fn stem(name: &str) -> String {
    let base = name.rsplit_once('.').map_or(name, |(s, _)| s);
    let s: String = base.chars().map(|c| if c.is_alphanumeric() || " -_()".contains(c) { c } else { '_' }).take(60).collect();
    let s = s.trim().to_string();
    if s.is_empty() { "clip".into() } else { s }
}

/// The clips of a kind, by name.
#[tauri::command(async)]
pub fn clip_list(kind: String) -> Result<Vec<String>, String> {
    let Ok(files) = std::fs::read_dir(dir(&kind)?) else { return Ok(Vec::new()) };
    let mut all: Vec<String> = files
        .flatten()
        .filter(|f| f.path().extension().and_then(|e| e.to_str()).is_some_and(|e| ours(&kind, e)))
        .filter_map(|f| f.file_name().into_string().ok())
        .collect();
    all.sort_by_key(|n| n.to_lowercase());
    Ok(all)
}

/// 16-bit samples (48 kHz, mono) as a WAV file.
fn wav(samples: &[u8]) -> Vec<u8> {
    const RATE: u32 = 48_000;
    let len = samples.len() as u32;
    let mut b = b"RIFF".to_vec();
    b.extend((36 + len).to_le_bytes());
    b.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    b.extend(RATE.to_le_bytes());
    b.extend((RATE * 2).to_le_bytes());
    b.extend([2, 0, 16, 0]);
    b.extend(b"data");
    b.extend(len.to_le_bytes());
    b.extend(samples);
    b
}

/// Keeps a new one. `data`: a picture's file, as it is (base64); `frames`:
/// a video's pictures, (ms, JPEG in base64); `sound`: 16-bit samples at 48
/// kHz, mono (base64), a video's or alone. Its name in the list.
#[tauri::command(async)]
pub fn clip_add(kind: String, name: String, data: Option<String>, frames: Option<Vec<(u32, String)>>, sound: Option<String>) -> Result<String, String> {
    let e = |e: &dyn std::fmt::Display| e.to_string();
    let bytes = |s: String| B64.decode(s).map_err(|x| e(&x));
    let sound = sound.map(bytes).transpose()?.map(|s| wav(&s));
    let (ext, main, beside) = match (kind.as_str(), data, frames) {
        ("sound", None, None) => ("wav", sound.ok_or("no sound")?, None),
        ("camera", Some(data), None) => {
            let b = bytes(data)?;
            let ext = match ttuyrmsh_core::upload::image_kind(&b) {
                Some("jpg" | "jpeg") => "jpg",
                Some("png") => "png",
                Some("gif") => "gif",
                Some("webp") => "webp",
                _ => return Err("not a picture".into()),
            };
            (ext, b, None)
        }
        ("camera", None, Some(frames)) if !frames.is_empty() => {
            let mut film = b"TTFILM1\n".to_vec();
            for (ms, jpeg) in frames {
                let jpeg = bytes(jpeg)?;
                film.extend(ms.to_le_bytes());
                film.extend((jpeg.len() as u32).to_le_bytes());
                film.extend(jpeg);
            }
            ("film", film, sound)
        }
        _ => return Err("nothing to keep".into()),
    };
    if main.len() > MOST {
        return Err("too big".into());
    }
    let dir = dir(&kind)?;
    let stem = stem(&name);
    // the name alone tells them apart: a film's sound goes by it too
    let taken = |s: &str| clip_list(kind.clone()).is_ok_and(|l| l.iter().any(|n| n.rsplit_once('.').is_some_and(|(had, _)| had == s)));
    let mut free = stem.clone();
    for n in 2.. {
        if !taken(&free) {
            break;
        }
        free = format!("{stem} ({n})");
    }
    if let Some(s) = beside {
        ttuyrmsh_core::session::write_private(&dir.join(format!("{free}.wav")), &s).map_err(|x| e(&x))?;
    }
    let name = format!("{free}.{ext}");
    ttuyrmsh_core::session::write_private(&dir.join(&name), &main).map_err(|x| e(&x))?;
    Ok(name)
}

#[tauri::command(async)]
pub fn clip_remove(kind: String, name: String) -> Result<(), String> {
    let path = file(&kind, &name)?;
    if path.extension().is_some_and(|e| e == "film") {
        let _ = std::fs::remove_file(path.with_extension("wav"));
    }
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

/// The running call shows it, or plays it. What sounds (base64 WAV), so the
/// page lets us hear it too.
#[tauri::command(async)]
pub fn clip_play(kind: String, name: String) -> Result<Option<String>, String> {
    let path = file(&kind, &name)?;
    let sound = if kind == "sound" || name.ends_with(".film") { std::fs::read(path.with_extension("wav")).ok() } else { None };
    crate::calls::say(|input| writeln!(input, "{} {}", if kind == "sound" { "play" } else { "show" }, path.display()))?;
    Ok(sound.map(|s| B64.encode(s)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_stay_in_the_folder() {
        assert_eq!(super::stem("../../eu rindo.gif"), "______eu rindo");
        assert_eq!(super::stem(".gif"), "clip");
        assert!(super::file("camera", "../x.gif").is_err());
        assert!(super::file("else", "x.gif").is_err());
    }

    #[test]
    fn a_wav_says_its_size() {
        let w = super::wav(&[1, 0, 2, 0]);
        assert_eq!((w.len(), &w[36..40], w[40]), (48, &b"data"[..], 4));
    }
}
