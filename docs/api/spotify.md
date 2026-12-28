# Spotify

The media buttons at the foot of the right column (`ui/music.js`; in the
terminal, `tui/music.rs`), what comes next, and your library. The requests
are in `crates/ttuyrmsh-spotify/src/api.rs`, the account and its token in
`crates/ttuyrmsh-spotify/src/music.rs`.

**The official Web API**, with a Client ID each person makes for themselves:
an app of the "Personal" tier serves its owner (who needs Premium) and up
to five people they add, so one can't be shipped. The controls need
Premium too.

| | |
|---|---|
| Sign-in | Authorization code with PKCE, no secret; back to `http://127.0.0.1:8898/callback` (another port when that one is taken: Spotify takes any on 127.0.0.1 with PKCE) |
| Kept | in the cache's own values (`workaccount`, key `spotify`): the Client ID, the refresh token, the token and its end |
| What plays | `GET /me/player`: every 10 s while playing and right after a song's end, 20 s paused, 45 s with nothing; not while the window is hidden, once a minute with nobody at the terminal |
| Controls | `PUT /me/player/play`, `pause`, `seek`, `volume`, `shuffle`, `repeat`; `POST /me/player/next`, `previous`, `queue`; `PUT /me/player` (another device) |
| Lists | `GET /me/player/queue`, `/me/playlists`, `/playlists/{id}/items`, `/albums/{id}/tracks`, `/me/tracks`, `/search` (10 of each at most) |
| Liked | `GET /me/library/contains` once a song, `PUT` and `DELETE /me/library` |

A 429 stops every request for as long as its `Retry-After` says. The
quota's size isn't published; it is one for all the apps of an account.

## This computer as a player

Optional (`crates/ttuyrmsh-spotify/src/player.rs`): [Soloist](https://developer.spotify.com/personal/documentation/soloist),
Spotify's own player without a window, run as a child of the app. Without
it, the buttons only control the Spotify open somewhere else.

- **Got from Spotify's site** on a click (`soloist-builds.spotifycdn.com`):
  its terms don't let us ship it. A build lasts 90 days from its date
  (`--version` says it); Settings offers the new one from 14 days before.
- **Its key** is another one than the Client ID, one per person: handed over
  through `setup-api-key`'s standard input, kept by Soloist, not by us.
- **Paired once** (`--pair`): picked in a Spotify app on the same network.
- **Started** when music is asked for and no device is active, or when this
  computer is picked in the devices' menu; then it is a device like any
  other (`ttuyrmsh (<computer>)`), commanded through the Web API. It stops
  with the app, however the app ends (on Linux, killed too). The commands (`ttuyrmsh spotify play`) don't start it.
- Its local WebSocket API has no password, so it stays off.
- All of it is in `~/.local/share/ttuyrmsh/soloist`, mode 0700.
