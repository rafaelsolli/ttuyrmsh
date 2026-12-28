//! Spotify in the window (`ui/music.js`): the sign-in, what plays, its
//! buttons, the queue and your library (`ttuyrmsh_core::music`).

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Manager};
use ttuyrmsh_core::{music, player};
use ttuyrmsh_core::spotify::{Act, Device, Entry, Login, Playing};

use crate::live::err;
use crate::work::http;
use crate::App;

/// Your account, without its tokens.
#[derive(Serialize)]
pub struct Account {
    name: String,
    client: String,
}

/// What plays, and in how long to ask again.
#[derive(Serialize)]
pub struct Now {
    playing: Option<Playing>,
    next_ms: u64,
}

/// the sign-in under way: another try ends it (it holds the port)
static SIGNING: Mutex<Option<tokio::task::AbortHandle>> = Mutex::new(None);

fn stop_signing() {
    if let Some(t) = SIGNING.lock().unwrap().take() {
        t.abort();
    }
}

/// Pictures through the app: the page fetches nothing.
fn seen(mut e: Entry) -> Entry {
    e.cover = e.cover.map(|c| crate::media_url(&c));
    e
}

fn all_seen(v: Vec<Entry>) -> Vec<Entry> {
    v.into_iter().map(seen).collect()
}

#[tauri::command]
pub fn music_account(h: AppHandle) -> Option<Account> {
    music::account(&h.state::<App>().cache).map(|a| Account { name: a.name, client: a.client })
}

/// Opens Spotify's page in your browser and waits for you to say yes there.
#[tauri::command]
pub async fn music_login(h: AppHandle, client: String) -> Result<String, String> {
    stop_signing();
    // the port of a try just ended is free a moment later
    tokio::task::yield_now().await;
    let login = Login::start(&client).await.map_err(err)?;
    let cache = h.state::<App>().cache.clone();
    ttuyrmsh_core::system::open_url(&login.url).map_err(err)?;
    let task = tokio::spawn(async move { music::finish(http(), &cache, &client, login).await });
    *SIGNING.lock().unwrap() = Some(task.abort_handle());
    match task.await {
        Ok(r) => r.map_err(err),
        Err(_) => Err("the sign-in was cancelled".into()),
    }
}

#[tauri::command]
pub fn music_login_stop() {
    stop_signing();
}

#[tauri::command]
pub fn music_forget(h: AppHandle) -> Result<(), String> {
    music::forget(&h.state::<App>().cache).map_err(err)
}

#[tauri::command]
pub async fn music_now(h: AppHandle) -> Result<Now, String> {
    let mut p = music::playing(http(), &h.state::<App>().cache).await.map_err(err)?;
    let next_ms = music::next_ask(p.as_ref()).as_millis() as u64;
    if let Some(p) = p.as_mut() {
        p.item = p.item.take().map(seen);
    }
    Ok(Now { playing: p, next_ms })
}

#[tauri::command]
pub async fn music_act(h: AppHandle, act: Act) -> Result<(), String> {
    music::act(http(), &h.state::<App>().cache, &act).await.map_err(err)
}

#[tauri::command]
pub async fn music_devices(h: AppHandle) -> Result<Vec<Device>, String> {
    music::devices(http(), &h.state::<App>().cache).await.map_err(err)
}

#[tauri::command]
pub async fn music_queue(h: AppHandle) -> Result<Vec<Entry>, String> {
    music::queue(http(), &h.state::<App>().cache).await.map(all_seen).map_err(err)
}

#[tauri::command]
pub async fn music_playlists(h: AppHandle) -> Result<Vec<Entry>, String> {
    music::playlists(http(), &h.state::<App>().cache).await.map(all_seen).map_err(err)
}

#[tauri::command]
pub async fn music_songs(h: AppHandle, of: String, from: usize) -> Result<(Vec<Entry>, usize), String> {
    music::songs(http(), &h.state::<App>().cache, &of, from).await.map(|(v, n)| (all_seen(v), n)).map_err(err)
}

#[tauri::command]
pub async fn music_search(h: AppHandle, words: String) -> Result<Vec<Entry>, String> {
    music::search(http(), &h.state::<App>().cache, &words).await.map(all_seen).map_err(err)
}

/// How far this computer's player is set up.
#[tauri::command]
pub fn player_state() -> player::State {
    player::state()
}

#[tauri::command]
pub async fn player_install() -> Result<(), String> {
    player::install(http()).await.map_err(err)
}

#[tauri::command(async)]
pub fn player_key(key: String) -> Result<(), String> {
    player::set_key(&key).map_err(err)
}

/// Waits until this computer is picked in Spotify.
#[tauri::command]
pub async fn player_pair() -> Result<(), String> {
    player::pair().await.map_err(err)
}

#[tauri::command(async)]
pub fn player_pair_stop() {
    player::pair_stop();
}

#[tauri::command(async)]
pub fn player_remove() -> Result<(), String> {
    player::remove().map_err(err)
}
