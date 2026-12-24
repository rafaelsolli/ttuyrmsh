//! The call running now, for whoever asks from outside it (`ttuyrmsh call
//! --status`, the MCP server): the call's process keeps a small private
//! file up to date and takes it away as it ends. A file nobody renewed is
//! from a call that died, and says nothing.

use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// A call says it is alive at least this often.
pub const RENEW_MS: i64 = 5_000;
/// Older than this, the file is a dead call's.
const STALE_MS: i64 = 20_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Running {
    /// in the call since then (none: still joining, `step` says where)
    pub since_ms: Option<i64>,
    pub renewed_ms: i64,
    pub step: String,
    pub muted: bool,
    pub camera: bool,
    pub sharing: bool,
    /// the others in it
    pub people: Vec<Person>,
    /// who waits in the lobby
    pub lobby: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub name: String,
    /// their camera is on
    pub camera: bool,
    /// and we take its picture (nine at most)
    pub shown: bool,
    /// they share a screen
    pub screen: bool,
}

fn path() -> Result<PathBuf> {
    Ok(ttuyrmsh_teams::session::cache_dir()?.join("call.json"))
}

pub fn write(r: &Running) -> Result<()> {
    ttuyrmsh_teams::session::write_private(&path()?, &serde_json::to_vec(r)?)
}

pub fn clear() {
    if let Ok(p) = path() {
        let _ = std::fs::remove_file(p);
    }
}

/// The call running now, if one is.
pub fn read() -> Option<Running> {
    alive(&std::fs::read(path().ok()?).ok()?, chrono::Utc::now().timestamp_millis())
}

fn alive(file: &[u8], now_ms: i64) -> Option<Running> {
    serde_json::from_slice::<Running>(file).ok().filter(|r| now_ms - r.renewed_ms < STALE_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dead_calls_file_says_nothing() {
        let r = Running { renewed_ms: 1_000_000, muted: true, people: vec![Person { name: "Ana".into(), camera: true, shown: true, screen: false }], ..Default::default() };
        let file = serde_json::to_vec(&r).unwrap();
        assert_eq!(alive(&file, 1_000_000 + RENEW_MS), Some(r));
        assert_eq!(alive(&file, 1_000_000 + STALE_MS), None);
        assert_eq!(alive(b"{", 0), None);
    }
}
