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

/// What the conversation of a session says of it now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    /// the name you gave it (`/rename`)
    pub yours: Option<String>,
    /// the title Claude Code gave it
    pub title: Option<String>,
    /// of the last answer: "Opus 5.6", "medium"
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// A conversation being followed: its file, how far it was read.
type Followed = HashMap<String, (PathBuf, u64, Said)>;
static FOLLOWED: Mutex<Option<Followed>> = Mutex::new(None);
/// read of one the first time; after that, only what was added
const FIRST: u64 = 2 << 20;

/// What the conversations of these sessions (folder, id) say now; the
/// others are no longer followed.
pub fn follow(sessions: &[(&str, &str)]) -> HashMap<String, Said> {
    let Ok(mut held) = FOLLOWED.lock() else { return HashMap::new() };
    let mut had = held.take().unwrap_or_default();
    let mut now = Followed::new();
    for (config, id) in sessions {
        let known = had.remove(*id).filter(|f| f.0.is_file());
        let Some(mut f) = known.or_else(|| Some((talk_file(Path::new(config), id)?, 0, Said::default()))) else { continue };
        let _ = catch_up(&mut f);
        now.insert(id.to_string(), f);
    }
    let out = now.iter().map(|(id, f)| (id.clone(), f.2.clone())).collect();
    *held = Some(now);
    out
}

/// The file of conversation `id`.
pub fn talk_file(config: &Path, id: &str) -> Option<PathBuf> {
    std::fs::read_dir(config.join("projects")).ok()?.flatten().map(|d| d.path().join(format!("{id}.jsonl"))).find(|p| p.is_file())
}

fn catch_up((path, read, said): &mut (PathBuf, u64, Said)) -> std::io::Result<()> {
    let len = std::fs::metadata(&*path)?.len();
    if len == *read {
        return Ok(());
    }
    if len < *read {
        *read = 0; // written anew
    }
    let from = (*read).max(len.saturating_sub(FIRST));
    let mut f = File::open(&*path)?;
    f.seek(SeekFrom::Start(from))?;
    let mut text = Vec::new();
    f.take(len - from).read_to_end(&mut text)?;
    // a line still being written is for the next time
    let Some(end) = text.iter().rposition(|b| *b == b'\n') else { return Ok(()) };
    text.truncate(end + 1);
    *read = from + text.len() as u64;
    let new = said_in(&text);
    said.yours = new.yours.or(said.yours.take());
    said.title = new.title.or(said.title.take());
    if new.model.is_some() {
        (said.model, said.effort) = (new.model, new.effort);
    }
    Ok(())
}

fn said_in(text: &[u8]) -> Said {
    let mut said = Said { yours: last_of(text, "custom-title", "customTitle"), title: last_of(text, "ai-title", "aiTitle"), ..Default::default() };
    // not a subagent's, nor what Claude Code writes in Claude's place
    for l in text.rsplit(|b| *b == b'\n').filter(|l| is(l, "assistant")) {
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(l) else { continue };
        if v["isSidechain"] == true {
            continue;
        }
        if let Some(m) = v["message"]["model"].as_str().and_then(model_name) {
            said.model = Some(m);
            said.effort = v["effort"].as_str().map(str::to_string);
            break;
        }
    }
    said
}

/// "claude-opus-5-6" → "Opus 5.6"; a date in it is left out.
fn model_name(id: &str) -> Option<String> {
    let id = id.rsplit_once("claude-")?.1;
    let parts: Vec<&str> = id.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    let name = parts.iter().find(|p| p.len() > 2 && p.chars().all(|c| c.is_ascii_alphabetic()))?;
    let number: Vec<&str> = parts.iter().copied().filter(|p| (1..3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit())).take(2).collect();
    Some(format!("{}{} {}", name[..1].to_uppercase(), &name[1..], number.join(".")).trim_end().to_string())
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
    let found = text.rsplit(|b| *b == b'\n').filter(|l| is(l, kind)).find_map(|l| serde_json::from_slice::<serde_json::Value>(l).ok()?[field].as_str().map(str::to_string));
    found.filter(|s| !s.trim().is_empty())
}

/// This line is of type `kind`.
fn is(line: &[u8], kind: &str) -> bool {
    let mark = format!("\"type\":\"{kind}\"");
    line.windows(mark.len()).any(|w| w == mark.as_bytes())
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
    fn follows_a_conversation() {
        use std::io::Write;
        let root = std::env::temp_dir().join(format!("ttuyrmsh-follow-{}", std::process::id()));
        let dir = root.join("projects/-x");
        std::fs::create_dir_all(&dir).unwrap();
        let config = root.display().to_string();
        let add = |s: &str| File::options().create(true).append(true).open(dir.join("s.jsonl")).unwrap().write_all(s.as_bytes()).unwrap();
        let now = || follow(&[(&config, "s")]).remove("s");
        assert_eq!(now(), None, "nothing said yet");
        let answer = |model: &str, effort: &str, side: bool| format!(r#"{{"type":"assistant","isSidechain":{side},"message":{{"model":"{model}"}},"effort":"{effort}"}}"#) + "\n";
        add(&(answer("claude-opus-5-6", "medium", false) + &answer("claude-haiku-5-5", "low", true) + &answer("<synthetic>", "low", false)));
        add("{\"type\":\"ai-title\",\"aiTitle\":\"Fix the login\"}\n");
        let s = now().unwrap();
        assert_eq!((s.yours.as_deref(), s.title.as_deref(), s.model.as_deref(), s.effort.as_deref()), (None, Some("Fix the login"), Some("Opus 5.6"), Some("medium")));
        // half a line waits for its end; what was known stays
        add("{\"type\":\"custom-title\",\"custom");
        assert_eq!(now().unwrap(), s);
        add("Title\":\"Login\"}\n");
        assert_eq!(now().unwrap(), Said { yours: Some("Login".into()), ..s });
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(model_name("claude-sonnet-4-5-20250929").as_deref(), Some("Sonnet 4.5"));
        assert_eq!(model_name("us.anthropic.claude-3-5-haiku-20241022-v1:0").as_deref(), Some("Haiku 3.5"));
        assert_eq!(model_name("claude-fable-5[1m]").as_deref(), Some("Fable 5"));
        assert_eq!(model_name("<synthetic>"), None);
    }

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
