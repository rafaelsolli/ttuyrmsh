//! ttuyrmsh-core: what every ttuyrmsh front-end shares on top of the
//! Teams client ([`ttuyrmsh_teams`]): the local cache, the rich-text
//! draft, history backfill, the Shared tab, due dates, notifications and
//! the Claude helpers.
//!
//! The Teams client's modules are re-exported here, so a front-end needs
//! only this crate: `ttuyrmsh_core::chatsvc` is `ttuyrmsh_teams::chatsvc`.

pub mod ai;
pub mod backfill;
pub mod cache;
pub mod callstatus;
pub mod draft;
pub mod keep;
pub mod music;
pub mod due;
pub mod notify;
pub mod player;
pub mod shared;
pub mod system;
pub mod tomd;
pub mod update;
pub mod worklists;

pub use ttuyrmsh_teams::{
    activity, auth, browser, calendar, calls, chatsvc, code, directory, emoji, feed, group_picture, html, links, mail, media, outlook_settings, palette, photos, polls, profiles, reactions, reqwest, teams_settings,
    scheduled, search, session, share, signatures, spotify, sync, teams, trouter, upload, work,
};
