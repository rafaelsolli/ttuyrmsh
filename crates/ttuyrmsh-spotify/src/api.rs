//! Spotify's Web API: the sign-in (authorization code with PKCE, back to a
//! port of this machine, no secret) and the player: what plays, the
//! controls, the devices, the queue, your playlists, the search.
//!
//! Each person brings a Client ID of their own (developer.spotify.com): an
//! app of Spotify's "Personal" tier serves its owner and five more people,
//! so one can't be shipped. The controls need Spotify Premium.

use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

use ttuyrmsh_core::auth::Pkce;

/// What the user registers in their app. With PKCE, Spotify takes any port
/// of 127.0.0.1 as long as the path is the registered one.
pub const REDIRECT: &str = "http://127.0.0.1:8898/callback";
const PORT: u16 = 8898;
const ACCOUNTS: &str = "https://accounts.spotify.com";
const API: &str = "https://api.spotify.com/v1";
const SCOPES: &str = "user-read-playback-state user-modify-playback-state user-read-currently-playing playlist-read-private playlist-read-collaborative user-library-read user-library-modify";
/// how long the browser has to come back
const LOGIN_WAIT: Duration = Duration::from_secs(300);
const TIMEOUT: Duration = Duration::from_secs(15);
/// the most results a type can have in a search (Personal tier)
const SEARCH: &str = "10";

/// What a sign-in or a refresh gives.
#[derive(Deserialize, Debug, Clone)]
pub struct Tokens {
    pub access_token: String,
    /// a refresh may give a new one, the old one then being over
    pub refresh_token: Option<String>,
    pub expires_in: i64,
}

/// The sign-in is over (taken back, or too old): only signing in again helps.
#[derive(Debug)]
pub struct SignedOut;
impl std::fmt::Display for SignedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Spotify asks you to sign in again")
    }
}
impl std::error::Error for SignedOut {}

/// Spotify asks to wait this many seconds.
#[derive(Debug)]
pub struct Wait(pub u64);
impl std::fmt::Display for Wait {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "too many requests to Spotify: again in {} s", self.0)
    }
}
impl std::error::Error for Wait {}

/// No device of yours has Spotify active.
#[derive(Debug)]
pub struct NoDevice;
impl std::fmt::Display for NoDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("open Spotify on a device first")
    }
}
impl std::error::Error for NoDevice {}

/// A Client ID as Spotify makes them: 32 hex digits.
pub fn client_id(s: &str) -> Result<String> {
    let s = s.trim();
    if s.len() != 32 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("that isn't a Client ID (32 letters and digits, on your app's page)");
    }
    Ok(s.to_string())
}

/// A sign-in under way: `url` is opened in the browser, `wait` hears it back.
pub struct Login {
    pub url: String,
    listener: TcpListener,
    client: String,
    redirect: String,
    state: String,
    pkce: Pkce,
}

impl Login {
    pub async fn start(client: &str) -> Result<Login> {
        let client = client_id(client)?;
        // the registered port, or any when something has it
        let listener = match TcpListener::bind(("127.0.0.1", PORT)).await {
            Ok(l) => l,
            Err(_) => TcpListener::bind(("127.0.0.1", 0)).await.context("listening for Spotify's answer")?,
        };
        let redirect = format!("http://127.0.0.1:{}/callback", listener.local_addr()?.port());
        let (pkce, state) = (Pkce::new(), Pkce::new().verifier);
        let mut u = Url::parse(&format!("{ACCOUNTS}/authorize"))?;
        u.query_pairs_mut()
            .append_pair("client_id", &client)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", &redirect)
            .append_pair("state", &state)
            .append_pair("scope", SCOPES)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &pkce.challenge);
        Ok(Login { url: u.into(), listener, client, redirect, state, pkce })
    }

    /// The code the browser brings back.
    async fn code(&self) -> Result<String> {
        loop {
            let (mut s, _) = self.listener.accept().await?;
            let mut buf = vec![0u8; 8192];
            let mut n = 0;
            // a connection that says nothing (a browser's spare one) doesn't hold the rest
            let read = async {
                while n < buf.len() && !buf[..n].windows(2).any(|w| w == b"\r\n") {
                    match s.read(&mut buf[n..]).await {
                        Ok(0) | Err(_) => break,
                        Ok(k) => n += k,
                    }
                }
            };
            let _ = tokio::time::timeout(Duration::from_secs(3), read).await;
            let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
            let got = answer(&line, &self.state);
            let (status, text) = match &got {
                None => ("404 Not Found", ""),
                Some(Ok(_)) => ("200 OK", "ttuyrmsh is connected to Spotify. You can close this tab."),
                Some(Err(_)) => ("200 OK", "Spotify was not connected. You can close this tab and try again in ttuyrmsh."),
            };
            let page = format!("<!DOCTYPE html><meta charset=utf-8><title>ttuyrmsh</title><body style=\"font:18px system-ui;text-align:center;margin-top:20vh\">{text}");
            let head = format!("HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", page.len());
            let _ = s.write_all(format!("{head}{page}").as_bytes()).await;
            let _ = s.shutdown().await;
            if let Some(got) = got {
                return got;
            }
        }
    }

    pub async fn wait(self, http: &Client) -> Result<Tokens> {
        let code = tokio::time::timeout(LOGIN_WAIT, self.code()).await.map_err(|_| anyhow!("Spotify's sign-in took too long: try again"))??;
        token(http, &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &self.redirect), ("client_id", &self.client), ("code_verifier", &self.pkce.verifier)]).await
    }
}

/// What a request line to our port says: none when it isn't Spotify's
/// answer to this sign-in (a favicon, another page's try).
fn answer(line: &str, state: &str) -> Option<Result<String>> {
    let path = line.strip_prefix("GET ")?.split(' ').next()?;
    let u = Url::parse("http://127.0.0.1").ok()?.join(path).ok()?;
    let param = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.to_string());
    if u.path() != "/callback" || param("state")? != state {
        return None;
    }
    Some(match (param("code"), param("error")) {
        (Some(c), _) => Ok(c),
        (_, Some(e)) if e == "access_denied" => Err(anyhow!("you didn't let ttuyrmsh in on Spotify's page")),
        (_, e) => Err(anyhow!("Spotify: {}", e.unwrap_or_else(|| "no code".into()))),
    })
}

async fn token(http: &Client, form: &[(&str, &str)]) -> Result<Tokens> {
    let r = http.post(format!("{ACCOUNTS}/api/token")).timeout(TIMEOUT).form(form).send().await.context("Spotify's sign-in")?;
    let status = r.status();
    let body: Value = r.json().await.unwrap_or_default();
    if !status.is_success() {
        let e = body["error"].as_str().unwrap_or("");
        if e == "invalid_grant" {
            return Err(SignedOut.into());
        }
        bail!("Spotify's sign-in: HTTP {}: {}", status.as_u16(), body["error_description"].as_str().unwrap_or(e));
    }
    serde_json::from_value(body).context("Spotify's sign-in")
}

pub async fn refresh(http: &Client, client: &str, refresh_token: &str) -> Result<Tokens> {
    token(http, &[("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("client_id", client)]).await
}

/// A song, an episode, a playlist, an album or an artist, as a row.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Entry {
    pub uri: String,
    /// "track", "episode", "playlist", "album", "artist"
    pub kind: String,
    pub name: String,
    /// its artists, its show, or whose playlist it is
    pub by: String,
    pub cover: Option<String>,
    pub url: Option<String>,
    pub ms: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// "computer", "smartphone", "speaker"…
    pub kind: String,
    pub active: bool,
    pub volume: Option<u8>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Playing {
    /// none: an ad, or nothing Spotify names
    pub item: Option<Entry>,
    pub playing: bool,
    pub at_ms: u64,
    pub device: Device,
    pub shuffle: bool,
    /// "off", "context", "track"
    pub repeat: String,
    /// the playlist or album it plays from
    pub context: Option<String>,
    /// in your library
    pub liked: bool,
}

/// What a button does.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Act {
    Play,
    Pause,
    Next,
    Previous,
    Seek { ms: u64 },
    Volume { percent: u8 },
    Shuffle { on: bool },
    Repeat { mode: String },
    /// play on that device
    Device { id: String },
    /// a song or an episode now, or a playlist, album or artist; with
    /// `context`, the song in its playlist or album, which goes on after it
    Start {
        uri: String,
        #[serde(default)]
        context: Option<String>,
    },
    /// these songs, one after the other
    Songs { uris: Vec<String> },
    Queue { uri: String },
    Like { uri: String, on: bool },
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// The smallest picture that is still sharp at 64 px.
fn cover(images: &Value) -> Option<String> {
    let all = images.as_array()?;
    let big = |i: &&Value| i["width"].as_u64().is_none_or(|w| w >= 64);
    all.iter().filter(big).min_by_key(|i| i["width"].as_u64().unwrap_or(u64::MAX)).or(all.first())?["url"].as_str().map(str::to_string)
}

fn entry(v: &Value) -> Option<Entry> {
    let uri = v["uri"].as_str().filter(|u| !u.is_empty())?.to_string();
    let kind = text(&v["type"]);
    let artists = || v["artists"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join(", ");
    let (by, images) = match kind.as_str() {
        "episode" => (text(&v["show"]["name"]), if v["images"].as_array().is_some_and(|a| !a.is_empty()) { &v["images"] } else { &v["show"]["images"] }),
        "playlist" => (text(&v["owner"]["display_name"]), &v["images"]),
        "track" => (artists(), &v["album"]["images"]),
        _ => (artists(), &v["images"]),
    };
    Some(Entry { uri, name: text(&v["name"]), by, cover: cover(images), url: v["external_urls"]["spotify"].as_str().map(str::to_string), ms: v["duration_ms"].as_u64().unwrap_or(0), kind })
}

/// Search leaves nulls among the items.
fn entries(v: &Value) -> Vec<Entry> {
    v.as_array().into_iter().flatten().filter_map(entry).collect()
}

fn device(v: &Value) -> Device {
    let volume = v["volume_percent"].as_u64().filter(|_| v["supports_volume"].as_bool() != Some(false));
    Device { id: text(&v["id"]), name: text(&v["name"]), kind: text(&v["type"]).to_lowercase(), active: v["is_active"].as_bool().unwrap_or(false), volume: volume.map(|n| n.min(100) as u8) }
}

fn playing(v: &Value) -> Playing {
    Playing {
        item: entry(&v["item"]),
        playing: v["is_playing"].as_bool().unwrap_or(false),
        at_ms: v["progress_ms"].as_u64().unwrap_or(0),
        device: device(&v["device"]),
        shuffle: v["shuffle_state"].as_bool().unwrap_or(false),
        repeat: v["repeat_state"].as_str().unwrap_or("off").to_string(),
        context: v["context"]["uri"].as_str().map(str::to_string),
        liked: false,
    }
}

/// Whether a song can be started inside `context` (only playlists and albums).
fn goes_on(context: &str) -> bool {
    context.starts_with("spotify:playlist:") || context.starts_with("spotify:album:")
}

/// The songs in a page of a playlist ("item"; "track" before 2026), of
/// your saved songs ("track") or of an album (themselves).
fn songs(items: &Value) -> Vec<Entry> {
    items.as_array().into_iter().flatten().filter_map(|i| entry(if i["item"].is_object() { &i["item"] } else if i["track"].is_object() { &i["track"] } else { i })).collect()
}

/// An action as Spotify takes it: (method, path, query, body).
fn request(act: &Act) -> (Method, &'static str, Vec<(&'static str, String)>, Option<Value>) {
    match act {
        Act::Play => (Method::PUT, "/me/player/play", vec![], None),
        Act::Pause => (Method::PUT, "/me/player/pause", vec![], None),
        Act::Next => (Method::POST, "/me/player/next", vec![], None),
        Act::Previous => (Method::POST, "/me/player/previous", vec![], None),
        Act::Seek { ms } => (Method::PUT, "/me/player/seek", vec![("position_ms", ms.to_string())], None),
        Act::Volume { percent } => (Method::PUT, "/me/player/volume", vec![("volume_percent", percent.min(&100).to_string())], None),
        Act::Shuffle { on } => (Method::PUT, "/me/player/shuffle", vec![("state", on.to_string())], None),
        Act::Repeat { mode } => (Method::PUT, "/me/player/repeat", vec![("state", mode.clone())], None),
        Act::Device { id } => (Method::PUT, "/me/player", vec![], Some(json!({ "device_ids": [id], "play": true }))),
        Act::Start { uri, context: Some(c) } if goes_on(c) => (Method::PUT, "/me/player/play", vec![], Some(json!({ "context_uri": c, "offset": { "uri": uri } }))),
        Act::Songs { uris } => (Method::PUT, "/me/player/play", vec![], Some(json!({ "uris": uris }))),
        Act::Start { uri, .. } => {
            let one = uri.starts_with("spotify:track:") || uri.starts_with("spotify:episode:");
            (Method::PUT, "/me/player/play", vec![], Some(if one { json!({ "uris": [uri] }) } else { json!({ "context_uri": uri }) }))
        }
        Act::Queue { uri } => (Method::POST, "/me/player/queue", vec![("uri", uri.clone())], None),
        Act::Like { uri, on } => (if *on { Method::PUT } else { Method::DELETE }, "/me/library", vec![("uris", uri.clone())], None),
    }
}

/// What a refusal of `path` means.
fn refusal(path: &str, status: StatusCode, body: &Value, retry: Option<u64>) -> anyhow::Error {
    let (reason, message) = (body["error"]["reason"].as_str().unwrap_or(""), body["error"]["message"].as_str().unwrap_or(""));
    match status.as_u16() {
        401 => SignedOut.into(),
        429 => Wait(retry.unwrap_or(30).max(1)).into(),
        // no device active: said so, or (Spotify closed everywhere) only "Not found."
        404 if reason == "NO_ACTIVE_DEVICE" || path.starts_with("/me/player") => NoDevice.into(),
        403 if reason == "PREMIUM_REQUIRED" || message.to_lowercase().contains("premium") => anyhow!("Spotify only lets Premium accounts do that"),
        403 if message.to_lowercase().contains("registered") => anyhow!("add your Spotify user to your app, in User Management on its page"),
        403 if message.contains("Restriction") => anyhow!("Spotify doesn't allow that right now"),
        n => anyhow!("Spotify: HTTP {n}: {message}"),
    }
}

/// The API with a token that is good now.
pub struct Api<'a> {
    pub http: &'a Client,
    pub token: &'a str,
}

impl Api<'_> {
    async fn call(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Result<Value> {
        let mut r = self.http.request(method.clone(), format!("{API}{path}")).timeout(TIMEOUT).query(query).bearer_auth(self.token);
        r = match body {
            Some(b) => r.json(b),
            // Spotify refuses a write that doesn't say its length
            None if method != Method::GET => r.header("Content-Length", "0"),
            None => r,
        };
        let r = r.send().await.context("asking Spotify")?;
        let status = r.status();
        let retry = r.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        // 204, or a word that isn't JSON: done, nothing to say
        let body: Value = r.json().await.unwrap_or_default();
        if status.is_success() {
            Ok(body)
        } else {
            Err(refusal(path, status, &body, retry))
        }
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let q: Vec<(&str, String)> = query.iter().map(|(k, v)| (*k, v.to_string())).collect();
        self.call(Method::GET, path, &q, None).await
    }

    /// Your name there.
    pub async fn me(&self) -> Result<String> {
        let v = self.get("/me", &[]).await?;
        Ok(v["display_name"].as_str().or(v["id"].as_str()).unwrap_or("Spotify").to_string())
    }

    /// What plays, or is paused; none: no device active.
    pub async fn playing(&self) -> Result<Option<Playing>> {
        let v = self.get("/me/player", &[("additional_types", "track,episode")]).await?;
        Ok(v.is_object().then(|| playing(&v)))
    }

    pub async fn liked(&self, uri: &str) -> Result<bool> {
        Ok(self.get("/me/library/contains", &[("uris", uri)]).await?[0].as_bool().unwrap_or(false))
    }

    pub async fn devices(&self) -> Result<Vec<Device>> {
        let v = self.get("/me/player/devices", &[]).await?;
        // a restricted one takes no commands
        Ok(v["devices"].as_array().into_iter().flatten().filter(|d| d["is_restricted"].as_bool() != Some(true)).map(device).filter(|d| !d.id.is_empty()).collect())
    }

    /// What comes next.
    pub async fn queue(&self) -> Result<Vec<Entry>> {
        Ok(entries(&self.get("/me/player/queue", &[]).await?["queue"]))
    }

    pub async fn playlists(&self) -> Result<Vec<Entry>> {
        Ok(entries(&self.get("/me/playlists", &[("limit", "50")]).await?["items"]))
    }

    /// The songs of a playlist or an album, or the ones you saved ("liked"),
    /// a page from `from`; and how many there are.
    pub async fn songs(&self, of: &str, from: usize) -> Result<(Vec<Entry>, usize)> {
        let path = match of.split(':').collect::<Vec<_>>()[..] {
            ["liked"] => "/me/tracks".to_string(),
            ["spotify", "playlist", id] if id.bytes().all(|b| b.is_ascii_alphanumeric()) => format!("/playlists/{id}/items"),
            ["spotify", "album", id] if id.bytes().all(|b| b.is_ascii_alphanumeric()) => format!("/albums/{id}/tracks"),
            _ => bail!("only a playlist or an album has songs to list"),
        };
        let v = self.get(&path, &[("limit", "50"), ("offset", &from.to_string())]).await?;
        Ok((songs(&v["items"]), v["total"].as_u64().unwrap_or(0) as usize))
    }

    /// Songs first, then playlists, albums and artists.
    pub async fn search(&self, words: &str) -> Result<Vec<Entry>> {
        let v = self.get("/search", &[("q", words), ("type", "track,playlist,album,artist"), ("limit", SEARCH)]).await?;
        Ok(["tracks", "playlists", "albums", "artists"].iter().flat_map(|k| entries(&v[*k]["items"])).collect())
    }

    /// Does `act`, on the device active or on `device`.
    pub async fn act(&self, act: &Act, device: Option<&str>) -> Result<()> {
        let (method, path, mut query, body) = request(act);
        query.extend(device.map(|d| ("device_id", d.to_string())));
        self.call(method, path, &query, body.as_ref()).await.map(drop)
    }
}

impl Act {
    /// It starts the music: with no device active, one is looked for.
    pub fn starts(&self) -> bool {
        matches!(self, Act::Play | Act::Start { .. } | Act::Songs { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_answer_to_this_sign_in_counts() {
        assert_eq!(answer("GET /callback?code=abc&state=s1 HTTP/1.1", "s1").unwrap().unwrap(), "abc");
        assert!(answer("GET /callback?code=abc&state=other HTTP/1.1", "s1").is_none());
        assert!(answer("GET /callback?code=abc HTTP/1.1", "s1").is_none());
        assert!(answer("GET /favicon.ico HTTP/1.1", "s1").is_none());
        assert!(answer("", "s1").is_none());
        assert!(answer("GET /callback?error=access_denied&state=s1 HTTP/1.1", "s1").unwrap().is_err());
    }

    #[tokio::test]
    async fn the_browser_comes_back_to_our_port() {
        let l = Login::start("0123456789abcdef0123456789abcdef").await.unwrap();
        let u = Url::parse(&l.url).unwrap();
        let param = |k: &str| u.query_pairs().find(|(n, _)| n == k).unwrap().1.to_string();
        let back = Url::parse(&param("redirect_uri")).unwrap();
        assert_eq!((back.host_str(), back.path()), (Some("127.0.0.1"), "/callback"));
        let (port, state) = (back.port().unwrap(), param("state"));
        let browser = async {
            let ask = |path: String| async move {
                let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).await.unwrap();
                let mut out = String::new();
                let _ = s.read_to_string(&mut out).await;
                out
            };
            assert!(ask("/favicon.ico".into()).await.starts_with("HTTP/1.1 404"));
            assert!(ask(format!("/callback?code=c0de&state={state}")).await.contains("connected"));
        };
        let (code, ()) = tokio::join!(l.code(), browser);
        assert_eq!(code.unwrap(), "c0de");
    }

    #[test]
    fn a_client_id_is_32_hex_digits() {
        assert!(client_id(" 0123456789abcdef0123456789abcdef\n").is_ok());
        assert!(client_id("https://developer.spotify.com").is_err());
    }

    #[test]
    fn what_plays() {
        let p = playing(&json!({
            "device": { "id": "d1", "name": "Notebook", "type": "Computer", "is_active": true, "volume_percent": 59, "supports_volume": true },
            "repeat_state": "context", "shuffle_state": true, "is_playing": true, "progress_ms": 61000,
            "context": { "uri": "spotify:playlist:p1" },
            "item": { "type": "track", "uri": "spotify:track:t1", "name": "Uma música", "duration_ms": 200000, "artists": [{ "name": "Ana" }, { "name": "Bia" }],
                "album": { "images": [{ "url": "https://i/640", "width": 640 }, { "url": "https://i/300", "width": 300 }, { "url": "https://i/64", "width": 64 }] } }
        }));
        let i = p.item.unwrap();
        assert_eq!((i.name.as_str(), i.by.as_str(), i.cover.as_deref(), i.ms), ("Uma música", "Ana, Bia", Some("https://i/64"), 200000));
        assert_eq!((p.playing, p.at_ms, p.shuffle, p.repeat.as_str(), p.device.volume), (true, 61000, true, "context", Some(59)));
        // an ad: nothing named, and a phone whose volume isn't ours to set
        let p = playing(&json!({ "device": { "id": null, "name": "x", "type": "Smartphone", "volume_percent": 100, "supports_volume": false }, "item": null, "is_playing": true, "context": null }));
        assert_eq!((p.item, p.device.volume), (None, None));
        // search's nulls, and a playlist's picture without a size
        let l = entries(&json!([null, { "type": "playlist", "uri": "spotify:playlist:p", "name": "Foco", "owner": { "display_name": "Caio" }, "images": [{ "url": "https://m/1", "width": null }] }]));
        assert_eq!((l.len(), l[0].by.as_str(), l[0].cover.as_deref()), (1, "Caio", Some("https://m/1")));
    }

    #[test]
    fn actions_as_spotify_takes_them() {
        let song = request(&Act::Start { uri: "spotify:track:1".into(), context: None }).3.unwrap();
        assert_eq!(song, json!({ "uris": ["spotify:track:1"] }));
        assert_eq!(request(&Act::Start { uri: "spotify:album:1".into(), context: None }).3.unwrap(), json!({ "context_uri": "spotify:album:1" }));
        let within = |c: &str| request(&Act::Start { uri: "spotify:track:1".into(), context: Some(c.into()) }).3.unwrap();
        assert_eq!(within("spotify:playlist:p"), json!({ "context_uri": "spotify:playlist:p", "offset": { "uri": "spotify:track:1" } }));
        assert_eq!(within("spotify:artist:a"), json!({ "uris": ["spotify:track:1"] }));
        assert_eq!(request(&Act::Like { uri: "spotify:track:1".into(), on: false }).0, Method::DELETE);
        assert_eq!(serde_json::from_value::<Act>(json!({ "do": "volume", "percent": 40 })).unwrap(), Act::Volume { percent: 40 });
        assert_eq!(serde_json::from_value::<Act>(json!({ "do": "next" })).unwrap(), Act::Next);
    }

    #[test]
    fn songs_of_each_kind_of_page() {
        let t = json!({ "type": "track", "uri": "spotify:track:1", "name": "Uma" });
        for page in [json!([{ "item": t }]), json!([{ "track": t }]), json!([t]), json!([{ "item": null }, { "item": t }])] {
            assert_eq!(songs(&page).iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Uma"]);
        }
    }

    #[test]
    fn refusals_say_what_to_do() {
        let e = |code: u16, body: Value| refusal("/me/player/play", StatusCode::from_u16(code).unwrap(), &body, Some(7));
        assert!(e(401, json!({})).is::<SignedOut>());
        assert_eq!(e(429, json!({})).downcast::<Wait>().unwrap().0, 7);
        assert!(e(404, json!({ "error": { "reason": "NO_ACTIVE_DEVICE", "message": "Player command failed: No active device found" } })).is::<NoDevice>());
        assert!(e(404, json!({ "error": { "status": 404, "message": "Not found." } })).is::<NoDevice>());
        assert!(!refusal("/playlists/x/items", StatusCode::NOT_FOUND, &json!({ "error": { "message": "Not found." } }), None).is::<NoDevice>());
        assert!(e(403, json!({ "error": { "reason": "PREMIUM_REQUIRED" } })).to_string().contains("Premium"));
    }
}
