//! Claude Code's earlier conversations, as `claude --resume` offers them:
//! read from what it keeps in `<config>/projects/<folder>/<id>.jsonl`. There
//! are thousands, gigabytes of them, most from programs (`claude -p`), which
//! it does not offer: the start of each says so and its folder, the end its
//! title, and no more than that is read, again only when a file changes.

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Past {
    pub id: String,
    pub name: String,
    pub dir: String,
    /// when it was last written to
    pub at: i64,
    #[serde(skip)]
    pub config: String,
    /// what is searched, folded: title, last request, folder, branch
    #[serde(skip)]
    words: String,
}

/// Each file read, as it was when read; None: not one to offer.
static READ: Mutex<Option<HashMap<PathBuf, (SystemTime, Option<Past>)>>> = Mutex::new(None);

const START: usize = 16 << 10;
const END: u64 = 64 << 10;
const SHOWN: usize = 50;

/// The conversations with all of `words` in them, the latest first: the
/// first ones, and how many there are.
pub fn find(configs: &[PathBuf], words: &str) -> (Vec<Past>, usize) {
    let mut all = read(configs);
    let want = fold(words);
    all.retain(|p| want.split_whitespace().all(|w| p.words.contains(w)));
    all.sort_by_key(|p| std::cmp::Reverse(p.at));
    // its folder gone (a worktree's), it cannot be taken up
    let mut there: HashMap<String, bool> = HashMap::new();
    all.retain(|p| *there.entry(p.dir.clone()).or_insert_with(|| Path::new(&p.dir).is_dir()));
    let n = all.len();
    all.truncate(SHOWN);
    (all, n)
}

/// One of them, as last read.
pub fn get(id: &str) -> Option<Past> {
    let read = READ.lock().ok()?;
    read.as_ref()?.values().filter_map(|(_, p)| p.as_ref()).find(|p| p.id == id).cloned()
}

fn read(configs: &[PathBuf]) -> Vec<Past> {
    let mut files = Vec::new();
    for c in configs {
        for dir in std::fs::read_dir(c.join("projects")).into_iter().flatten().flatten() {
            for f in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
                let path = f.path();
                if path.extension().is_none_or(|e| e != "jsonl") {
                    continue;
                }
                if let Some(at) = f.metadata().ok().and_then(|m| m.modified().ok()) {
                    files.push((path, at, c.as_path()));
                }
            }
        }
    }
    let Ok(mut kept) = READ.lock() else { return Vec::new() };
    let had = kept.take().unwrap_or_default();
    let (same, new): (Vec<_>, Vec<_>) = files.into_iter().partition(|(p, at, _)| had.get(p).is_some_and(|h| h.0 == *at));
    let mut now: HashMap<_, _> = same.into_iter().filter_map(|(p, ..)| had.get(&p).cloned().map(|h| (p, h))).collect();
    std::thread::scope(|s| {
        let hands: Vec<_> = new
            .chunks(new.len().div_ceil(6).max(1))
            .map(|some| s.spawn(move || some.iter().map(|(p, at, c)| (p.clone(), (*at, one(p, *at, c)))).collect::<Vec<_>>()))
            .collect();
        for h in hands {
            now.extend(h.join().unwrap_or_default());
        }
    });
    let out = now.values().filter_map(|(_, p)| p.clone()).collect();
    *kept = Some(now);
    out
}

fn one(path: &Path, at: SystemTime, config: &Path) -> Option<Past> {
    let mut f = File::open(path).ok()?;
    let mut start = Vec::new();
    f.by_ref().take(START as u64).read_to_end(&mut start).ok()?;
    // a long first request: what says it comes after
    if value(&start, "entrypoint").is_none() && start.len() == START {
        f.by_ref().take(END).read_to_end(&mut start).ok()?;
    }
    if value(&start, "entrypoint")?.starts_with("sdk") {
        return None;
    }
    let dir = value(&start, "cwd")?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(END))).ok()?;
    let mut end = Vec::new();
    f.read_to_end(&mut end).ok()?;
    let last = last_of(&end, "last-prompt", "lastPrompt").unwrap_or_default();
    let title = last_of(&end, "custom-title", "customTitle").or_else(|| last_of(&end, "ai-title", "aiTitle"));
    // one with nothing asked is not one
    let name = title.unwrap_or_else(|| line(&last));
    if name.is_empty() {
        return None;
    }
    let branch = value(&end, "gitBranch").unwrap_or_default();
    Some(Past {
        id: path.file_stem()?.to_str()?.to_string(),
        words: fold(&format!("{name} {last} {dir} {branch}")),
        name,
        dir,
        at: at.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64,
        config: config.display().to_string(),
    })
}

/// The first `"key":"…"` in `text`: quotes inside a string are escaped, so
/// what someone wrote never looks like one.
fn value(text: &[u8], key: &str) -> Option<String> {
    let key = format!("\"{key}\":\"");
    let i = text.windows(key.len()).position(|w| w == key.as_bytes())? + key.len() - 1;
    serde_json::Deserializer::from_slice(&text[i..]).into_iter::<String>().next()?.ok()
}

/// `field` of the last line of type `kind`.
fn last_of(text: &[u8], kind: &str, field: &str) -> Option<String> {
    let mark = format!("\"type\":\"{kind}\"");
    let has = |l: &[u8]| l.windows(mark.len()).any(|w| w == mark.as_bytes());
    let found = text.rsplit(|b| *b == b'\n').filter(|l| has(l)).find_map(|l| serde_json::from_slice::<serde_json::Value>(l).ok()?[field].as_str().map(str::to_string));
    found.filter(|s| !s.trim().is_empty())
}

fn line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect()
}

/// As the page's own filters compare: no accents, no capitals.
fn fold(s: &str) -> String {
    s.to_lowercase().chars().map(|c| match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        c => c,
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_what_resume_does() {
        let root = std::env::temp_dir().join(format!("ttuyrmsh-past-{}", std::process::id()));
        let dir = root.join("projects/-x");
        std::fs::create_dir_all(&dir).unwrap();
        let here = serde_json::to_string(&root.display().to_string()).unwrap();
        let put = |id: &str, entry: &str, cwd: &str, end: &str| {
            let user = format!(r#"{{"type":"user","message":{{"content":"say \"cwd\":\"/no\""}},"entrypoint":"{entry}","cwd":{cwd},"gitBranch":"main"}}"#);
            std::fs::write(dir.join(format!("{id}.jsonl")), format!("{user}\n{end}\n")).unwrap();
        };
        put("a", "cli", &here, "{\"type\":\"ai-title\",\"aiTitle\":\"Old\"}\n{\"type\":\"ai-title\",\"aiTitle\":\"Exportação lenta\"}\n{\"type\":\"last-prompt\",\"lastPrompt\":\"veja o índice\"}");
        put("b", "cli", &here, "{\"type\":\"last-prompt\",\"lastPrompt\":\"só\\n um pedido\"}");
        put("c", "sdk-cli", &here, "{\"type\":\"last-prompt\",\"lastPrompt\":\"by a program\"}");
        put("d", "cli", "\"/no/such/folder\"", "{\"type\":\"last-prompt\",\"lastPrompt\":\"folder gone\"}");
        put("e", "cli", &here, "");
        let names = |q: &str| {
            let (got, n) = find(std::slice::from_ref(&root), q);
            assert_eq!(got.len(), n);
            let mut v: Vec<String> = got.into_iter().map(|p| p.name).collect();
            v.sort();
            v
        };
        assert_eq!(names(""), ["Exportação lenta", "só um pedido"]);
        assert_eq!(names("indice EXPORTACAO"), ["Exportação lenta"]);
        assert!(names("program").is_empty());
        assert_eq!(get("a").unwrap().dir, root.display().to_string());
        // changed: read again
        put("b", "cli", &here, "{\"type\":\"custom-title\",\"customTitle\":\"Renamed, and longer\"}");
        File::options().write(true).open(dir.join("b.jsonl")).unwrap().set_modified(SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(names("renamed"), ["Renamed, and longer"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
