//! Your Spotify account, shared by the window, the terminal app and the
//! commands: kept in the cache's own values (the file only you can read),
//! its token refreshed when it is about to end.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

use crate::cache::Cache;
use crate::player;
use crate::reqwest::Client;
use crate::spotify::{self, Act, Api, Device, Entry, Login, NoDevice, Playing, SignedOut, Tokens, Wait};
use crate::worklists::{self, ACCOUNT};

const KEY: &str = "spotify";
/// a token this close to its end (ms) is changed first
const MARGIN: i64 = 60_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Account {
    pub client: String,
    pub name: String,
    refresh: String,
    #[serde(default)]
    access: String,
    #[serde(default)]
    until_ms: i64,
}

pub fn account(cache: &Cache) -> Option<Account> {
    worklists::get::<Account>(cache, ACCOUNT, KEY).filter(|a| !a.refresh.is_empty())
}

/// Forgets the account here (Spotify's own page takes the access back).
pub fn forget(cache: &Cache) -> Result<()> {
    *LIKED.lock().unwrap() = None;
    worklists::put::<Account>(cache, ACCOUNT, KEY, None)
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Account {
    fn take(&mut self, t: Tokens) {
        self.until_ms = now() + t.expires_in * 1000;
        self.access = t.access_token;
        if let Some(r) = t.refresh_token.filter(|r| !r.is_empty()) {
            self.refresh = r;
        }
    }
}

/// Ends the sign-in `login` once the browser is back; your name there.
pub async fn finish(http: &Client, cache: &Cache, client: &str, login: Login) -> Result<String> {
    let t = login.wait(http).await?;
    let mut a = Account { client: spotify::client_id(client)?, name: String::new(), refresh: String::new(), access: String::new(), until_ms: 0 };
    a.take(t);
    a.name = Api { http, token: &a.access }.me().await?;
    worklists::put(cache, ACCOUNT, KEY, Some(&a))?;
    Ok(a.name)
}

/// one refresh at a time: a second one with the same token could end both
static REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Spotify asked to wait: nothing goes out before
static HOLD: Mutex<Option<Instant>> = Mutex::new(None);
/// whether the song on now is in your library: asked once a song
static LIKED: Mutex<Option<(String, bool)>> = Mutex::new(None);

/// A token good now. `bad`: one Spotify just refused, not to be used again.
async fn token(http: &Client, cache: &Cache, bad: Option<&str>) -> Result<String> {
    let good = |a: &Account| a.until_ms - MARGIN > now() && bad != Some(a.access.as_str());
    let _one = REFRESH.lock().await;
    let mut a = account(cache).context("connect Spotify first")?;
    if good(&a) {
        return Ok(a.access);
    }
    match spotify::refresh(http, &a.client, &a.refresh).await {
        Ok(t) => a.take(t),
        // the other program (window, terminal) may have changed it meanwhile
        Err(e) if e.is::<SignedOut>() => match account(cache) {
            Some(b) if b.refresh != a.refresh && good(&b) => return Ok(b.access),
            _ => return Err(e),
        },
        Err(e) => return Err(e),
    }
    worklists::put(cache, ACCOUNT, KEY, Some(&a))?;
    Ok(a.access)
}

/// Runs `$call` with a good token, once more if Spotify refuses it, and
/// keeps quiet for as long as Spotify asks.
macro_rules! asking {
    ($http:expr, $cache:expr, |$api:ident| $call:expr) => {{
        if let Some(t) = *HOLD.lock().unwrap() {
            let left = t.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                return Err(Wait(left.as_secs() + 1).into());
            }
        }
        let first = token($http, $cache, None).await?;
        let mut r = {
            let $api = Api { http: $http, token: &first };
            $call
        };
        if r.as_ref().is_err_and(|e| e.is::<SignedOut>()) {
            let again = token($http, $cache, Some(&first)).await?;
            let $api = Api { http: $http, token: &again };
            r = $call;
        }
        if let Some(Wait(s)) = r.as_ref().err().and_then(|e| e.downcast_ref::<Wait>()) {
            *HOLD.lock().unwrap() = Some(Instant::now() + Duration::from_secs(*s));
        }
        r
    }};
}

/// What plays, and whether you like it.
pub async fn playing(http: &Client, cache: &Cache) -> Result<Option<Playing>> {
    let Some(mut p) = asking!(http, cache, |api| api.playing().await)? else { return Ok(None) };
    if let Some(uri) = p.item.as_ref().filter(|i| i.kind == "track").map(|i| i.uri.clone()) {
        let known = LIKED.lock().unwrap().clone().filter(|(u, _)| *u == uri);
        p.liked = match known {
            Some((_, l)) => l,
            // the heart alone fails: the song still shows
            None => match asking!(http, cache, |api| api.liked(&uri).await) {
                Ok(l) => {
                    *LIKED.lock().unwrap() = Some((uri, l));
                    l
                }
                Err(_) => false,
            },
        };
    }
    Ok(Some(p))
}

/// This computer in the list of devices while its player isn't running.
pub const HERE: &str = "here";
/// how long this computer's player has to show among your devices
const SHOWS: Duration = Duration::from_secs(20);

/// Does `act`. Music with no device active starts on this computer when
/// its player is set up (`player`), else on a device that is open.
pub async fn act(http: &Client, cache: &Cache, act: &Act) -> Result<()> {
    if matches!(act, Act::Device { id } if id == HERE) {
        let id = here(http, cache).await?;
        return asking!(http, cache, |api| api.act(&Act::Device { id: id.clone() }, None).await);
    }
    match asking!(http, cache, |api| api.act(act, None).await) {
        Err(e) if e.is::<NoDevice>() && act.starts() => {
            let on = if player::state().ready() { here(http, cache).await? } else { open_devices(http, cache).await?.into_iter().next().ok_or(NoDevice)?.id };
            asking!(http, cache, |api| api.act(act, Some(&on)).await).map_err(|e| if e.is::<NoDevice>() { anyhow!("your Spotify device doesn't answer: open Spotify on it") } else { e })?;
        }
        // Spotify refuses a play while it plays and a pause while it is paused
        // (someone's screen was late): it is as asked, so nothing went wrong
        Err(e) if matches!(act, Act::Play | Act::Pause) && !e.is::<NoDevice>() => {
            let now = playing(http, cache).await.ok().flatten().is_some_and(|p| p.playing);
            if now != matches!(act, Act::Play) {
                return Err(e);
            }
        }
        r => r?,
    }
    if let Act::Like { uri, on } = act {
        *LIKED.lock().unwrap() = Some((uri.clone(), *on));
    }
    Ok(())
}

/// This computer's device, its player started if it has to be.
async fn here(http: &Client, cache: &Cache) -> Result<String> {
    let name = player::name();
    let began = Instant::now();
    let mut started = false;
    loop {
        if let Some(d) = open_devices(http, cache).await?.into_iter().find(|d| d.name == name) {
            return Ok(d.id);
        }
        if !started {
            tokio::task::spawn_blocking(player::start).await??;
            started = true;
        }
        if let Some(e) = player::failed() {
            return Err(e);
        }
        if began.elapsed() > SHOWS {
            return Err(anyhow!("this computer's player didn't show in Spotify: pair it again in Settings"));
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}

async fn open_devices(http: &Client, cache: &Cache) -> Result<Vec<Device>> {
    asking!(http, cache, |api| api.devices().await)
}

/// Your devices, this computer among them when its player is set up.
pub async fn devices(http: &Client, cache: &Cache) -> Result<Vec<Device>> {
    let mut all = open_devices(http, cache).await?;
    let name = player::name();
    if player::state().ready() && !all.iter().any(|d| d.name == name) {
        all.insert(0, Device { id: HERE.into(), name, kind: "computer".into(), ..Default::default() });
    }
    Ok(all)
}

pub async fn queue(http: &Client, cache: &Cache) -> Result<Vec<Entry>> {
    asking!(http, cache, |api| api.queue().await)
}

pub async fn playlists(http: &Client, cache: &Cache) -> Result<Vec<Entry>> {
    asking!(http, cache, |api| api.playlists().await)
}

/// See [`Api::songs`].
pub async fn songs(http: &Client, cache: &Cache, of: &str, from: usize) -> Result<(Vec<Entry>, usize)> {
    asking!(http, cache, |api| api.songs(of, from).await)
}

pub async fn search(http: &Client, cache: &Cache, words: &str) -> Result<Vec<Entry>> {
    asking!(http, cache, |api| api.search(words).await)
}

/// How long until what plays is worth asking again: soon after the song
/// ends, else now and then (it may be changed on another device).
pub fn next_ask(p: Option<&Playing>) -> Duration {
    match p {
        Some(p) if p.playing => {
            let left = p.item.as_ref().map_or(10_000, |i| i.ms.saturating_sub(p.at_ms) + 700);
            Duration::from_millis(left.clamp(1_000, 10_000))
        }
        Some(_) => Duration::from_secs(20),
        None => Duration::from_secs(45),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refresh_keeps_the_old_token_unless_it_brings_one() {
        let mut a = Account { client: "c".into(), name: "Ana".into(), refresh: "r1".into(), access: String::new(), until_ms: 0 };
        a.take(Tokens { access_token: "a1".into(), refresh_token: None, expires_in: 3600 });
        assert_eq!((a.access.as_str(), a.refresh.as_str()), ("a1", "r1"));
        assert!(a.until_ms > now() + 3_500_000);
        a.take(Tokens { access_token: "a2".into(), refresh_token: Some("r2".into()), expires_in: 3600 });
        assert_eq!((a.access.as_str(), a.refresh.as_str()), ("a2", "r2"));
    }

    #[test]
    fn asked_again_when_the_song_ends() {
        let song = |at_ms| Playing { playing: true, at_ms, item: Some(Entry { ms: 200_000, ..Default::default() }), ..Default::default() };
        assert_eq!(next_ask(Some(&song(0))), Duration::from_secs(10));
        assert_eq!(next_ask(Some(&song(197_000))), Duration::from_millis(3_700));
        assert_eq!(next_ask(Some(&song(300_000))), Duration::from_secs(1));
        assert_eq!(next_ask(None), Duration::from_secs(45));
    }

    /// Reads every list of your own account (nothing is changed or played);
    /// prints counts only.
    #[tokio::test]
    #[ignore]
    async fn live_lists() {
        let (http, cache) = (crate::chatsvc::http_client(), Cache::open_default().unwrap());
        let whole = |v: &[Entry]| v.iter().filter(|e| !e.name.is_empty() && !e.uri.is_empty()).count();
        println!("playing: {:?}", playing(&http, &cache).await.map(|p| p.map(|p| (p.playing, p.item.is_some(), p.context.is_some()))));
        println!("devices: {:?}", devices(&http, &cache).await.map(|v| v.len()));
        println!("queue: {:?}", queue(&http, &cache).await.map(|v| (v.len(), whole(&v))));
        let lists = playlists(&http, &cache).await.unwrap();
        println!("playlists: {} ({} whole, {} with a cover)", lists.len(), whole(&lists), lists.iter().filter(|e| e.cover.is_some()).count());
        for of in lists.iter().take(3).map(|e| e.uri.as_str()).chain(["liked"]) {
            println!("songs: {:?}", songs(&http, &cache, of, 0).await.map(|(v, total)| (v.len(), whole(&v), total)));
        }
        let found = search(&http, &cache, "samba").await.unwrap();
        for kind in ["track", "playlist", "album", "artist"] {
            println!("found {kind}: {}", found.iter().filter(|e| e.kind == kind).count());
        }
        let album = found.iter().find(|e| e.kind == "album").unwrap();
        println!("an album's songs: {:?}", songs(&http, &cache, &album.uri, 0).await.map(|(v, total)| (v.len(), whole(&v), total)));
    }
}
