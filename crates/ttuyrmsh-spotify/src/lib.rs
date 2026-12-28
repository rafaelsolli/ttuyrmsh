//! ttuyrmsh-spotify: your Spotify in ttuyrmsh, apart from the Teams client.
//!
//! - [`api`]: Spotify's Web API: the sign-in, what plays, its buttons, your
//!   library.
//! - [`music`]: your account (kept in ttuyrmsh-core's cache) and what a
//!   front-end asks with it.
//! - [`player`]: this computer as one of your devices, through Soloist.
//!
//! From ttuyrmsh-core it takes the cache, and nothing there knows of it.

pub mod api;
pub mod music;
pub mod player;

pub use api::{Act, Device, Entry, Login, Playing};
