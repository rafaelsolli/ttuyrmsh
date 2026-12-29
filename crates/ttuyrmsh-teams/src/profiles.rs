//! Display names for people, from the middle-tier `fetchShortProfile` API,
//! cached on disk (~/.cache/ttuyrmsh/profiles.json) since names rarely change.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::chatsvc::{ChatClient, Conversation};
use crate::session::{cache_dir, write_private, Session};

#[derive(Default, Clone)]
pub struct Names {
    map: HashMap<String, String>,
    /// your own nicknames, by MRI or chat id (kept in the cache, not here)
    nicks: HashMap<String, String>,
    /// who is in the groups without a name, by chat id: their title
    rosters: HashMap<String, Roster>,
}

/// The people of a group, and the `rosterVersion` they were read at: it
/// changes when someone comes in or goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Roster {
    pub version: u64,
    pub members: Vec<String>,
}

fn rosters_path() -> Result<PathBuf> {
    Ok(cache_dir()?.join("rosters.json"))
}

fn read_json<T: serde::de::DeserializeOwned + Default>(p: Result<PathBuf>) -> T {
    p.ok().and_then(|p| std::fs::read(p).ok()).and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

fn path() -> Result<PathBuf> {
    Ok(cache_dir()?.join("profiles.json"))
}

impl Names {
    pub fn load() -> Self {
        Self { map: read_json(path()), nicks: HashMap::new(), rosters: read_json(rosters_path()) }
    }

    pub fn save(&self) -> Result<()> {
        write_private(&path()?, &serde_json::to_vec(&self.map)?)
    }

    /// The name to show: your nickname for them, else their name.
    pub fn get(&self, mri: &str) -> Option<&str> {
        self.nicks.get(mri).or_else(|| self.map.get(mri)).map(String::as_str)
    }

    /// Their own name, whatever you call them (what a mention carries).
    pub fn real(&self, mri: &str) -> Option<&str> {
        self.map.get(mri).map(String::as_str)
    }

    /// Your nickname for a person (MRI) or a chat (its id).
    pub fn nick(&self, key: &str) -> Option<&str> {
        self.nicks.get(key).map(String::as_str)
    }

    pub fn nicks(&self) -> &HashMap<String, String> {
        &self.nicks
    }

    pub fn set_nicks(&mut self, nicks: HashMap<String, String>) {
        self.nicks = nicks;
    }

    /// The same names without the nicknames.
    pub fn without_nicks(&self) -> Names {
        Names { map: self.map.clone(), nicks: HashMap::new(), rosters: self.rosters.clone() }
    }

    /// The names another copy looked up meanwhile; nicknames and groups
    /// stay as they are here.
    pub fn learn(&mut self, other: Names) {
        self.map.extend(other.map);
    }

    pub fn roster(&self, conv: &str) -> Option<&[String]> {
        self.rosters.get(conv).map(|r| r.members.as_slice())
    }

    pub fn set_rosters(&mut self, found: impl IntoIterator<Item = (String, Roster)>) {
        self.rosters.extend(found);
    }

    pub fn save_rosters(&self) -> Result<()> {
        write_private(&rosters_path()?, &serde_json::to_vec(&self.rosters)?)
    }

    /// The groups without a name whose people are not known, or changed
    /// since: (chat id, `rosterVersion`), for `ChatClient::rosters`.
    pub fn stale_groups<'a>(&self, convs: impl IntoIterator<Item = &'a Conversation>) -> Vec<(String, u64)> {
        convs
            .into_iter()
            .filter(|c| c.is_unnamed_group())
            .map(|c| (c.id.clone(), c.roster_version()))
            .filter(|(id, v)| self.rosters.get(id).is_none_or(|r| r.version != *v))
            .collect()
    }

    /// Reads who is in the groups of `convs` without a name, and their
    /// names: what their titles are made of.
    pub async fn resolve_groups(&mut self, http: &reqwest::Client, session: &Session, client: &ChatClient, convs: &[Conversation]) -> Result<()> {
        let found = client.rosters(self.stale_groups(convs)).await;
        if !found.is_empty() {
            self.set_rosters(found);
            self.save_rosters()?;
        }
        let people: Vec<String> = convs.iter().filter(|c| c.is_unnamed_group()).filter_map(|c| self.roster(&c.id)).flatten().cloned().collect();
        self.resolve(http, session, people).await?;
        Ok(())
    }

    /// Every (MRI, name) known.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.map.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub fn insert(&mut self, mri: String, name: String) {
        if !name.is_empty() {
            self.map.insert(mri, name);
        }
    }

    /// Looks up every MRI not cached yet. Returns how many were added.
    pub async fn resolve(
        &mut self,
        http: &reqwest::Client,
        session: &Session,
        mris: impl IntoIterator<Item = String>,
    ) -> Result<usize> {
        let mut missing: Vec<String> = mris
            .into_iter()
            .filter(|m| !self.map.contains_key(m))
            .collect();
        missing.sort();
        missing.dedup();
        let mut added = 0;
        for chunk in missing.chunks(100) {
            let mut found = fetch_short_profiles(http, session, chunk).await?;
            // people of other organizations: Teams' other lookup
            let named: std::collections::HashSet<&str> = found.iter().filter(|p| p.display_name.as_deref().is_some_and(|n| !n.is_empty())).map(|p| p.mri.as_str()).collect();
            let outside: Vec<String> = chunk.iter().filter(|m| m.starts_with("8:") && !named.contains(m.as_str())).cloned().collect();
            if !outside.is_empty() {
                found.extend(fetch_federated(http, session, &outside).await.unwrap_or_default());
            }
            for p in found {
                if let Some(name) = p.display_name.filter(|n| !n.is_empty()) {
                    self.map.insert(p.mri, name);
                    added += 1;
                }
            }
        }
        if added > 0 {
            self.save()?;
        }
        Ok(added)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ShortProfile {
    #[serde(default)]
    pub mri: String,
    #[serde(rename = "displayName")]
    pub display_name: Option<String>,
    pub email: Option<String>,
    #[serde(rename = "jobTitle", default)]
    pub job_title: Option<String>,
    #[serde(default)]
    pub department: Option<String>,
    #[serde(rename = "companyName", default)]
    pub company_name: Option<String>,
    /// "Member", "Guest"…
    #[serde(rename = "userType", default)]
    pub user_type: Option<String>,
}

pub async fn fetch_short_profiles(
    http: &reqwest::Client,
    session: &Session,
    mris: &[String],
) -> Result<Vec<ShortProfile>> {
    let url = format!(
        "{}/beta/users/fetchShortProfile?isMailAddress=false&enableGuest=true&includeIBBarredUsers=true&skypeTeamsInfo=true&includeBots=true",
        session.middle_tier_url()
    );
    let resp = http
        .post(url)
        .bearer_auth(&session.access_token)
        .header("X-Skypetoken", &session.skype_token)
        .header("Accept", "application/json")
        .json(mris)
        .send()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        bail!("fetchShortProfile: HTTP {status}: {body}");
    }
    #[derive(Deserialize)]
    struct Resp {
        value: Vec<ShortProfile>,
    }
    Ok(serde_json::from_str::<Resp>(&body)?.value)
}

/// People of other organizations (federated, "external" in Teams): their
/// short profile (name, e-mail) as Teams web asks for it;
/// `fetch_short_profiles` knows only your organization's.
pub async fn fetch_federated(http: &reqwest::Client, session: &Session, mris: &[String]) -> Result<Vec<ShortProfile>> {
    let url = format!("{}/beta/users/fetchFederated", session.middle_tier_url());
    let resp = http
        .post(url)
        .bearer_auth(&session.access_token)
        .header("X-Skypetoken", &session.skype_token)
        .header("Accept", "application/json")
        .json(mris)
        .send()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        bail!("fetchFederated: HTTP {status}: {}", body.chars().take(200).collect::<String>());
    }
    #[derive(Deserialize)]
    struct Resp {
        value: Vec<ShortProfile>,
    }
    Ok(serde_json::from_str::<Resp>(&body)?.value)
}

/// The people with these e-mail addresses (`fetchShortProfile` with
/// `isMailAddress=true`): how an address becomes an MRI. Addresses
/// nobody has are left out.
pub async fn fetch_by_email(http: &reqwest::Client, session: &Session, emails: &[String]) -> Result<Vec<ShortProfile>> {
    let url = format!(
        "{}/beta/users/fetchShortProfile?isMailAddress=true&enableGuest=true&includeIBBarredUsers=true&skypeTeamsInfo=true",
        session.middle_tier_url()
    );
    let resp = http
        .post(url)
        .bearer_auth(&session.access_token)
        .header("X-Skypetoken", &session.skype_token)
        .header("Accept", "application/json")
        .json(emails)
        .send()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        bail!("fetchShortProfile by e-mail: HTTP {status}");
    }
    #[derive(Deserialize)]
    struct Resp {
        #[serde(default)]
        value: Vec<ShortProfile>,
    }
    // an address nobody has can come back as an entry without an MRI
    Ok(serde_json::from_str::<Resp>(&body)?.value.into_iter().filter(|p| !p.mri.is_empty()).collect())
}

/// People in the organization whose name (or address) matches `query`,
/// best first: the search Teams' "new chat" box uses.
pub async fn search(http: &reqwest::Client, session: &Session, query: &str) -> Result<Vec<ShortProfile>> {
    let url = format!(
        "{}/beta/users/searchV2?includeDLs=false&includeBots=false&enableGuest=true&source=newChat&skypeTeamsInfo=true",
        session.middle_tier_url()
    );
    let resp = http
        .post(url)
        .bearer_auth(&session.access_token)
        .header("X-Skypetoken", &session.skype_token)
        .json(&query)
        .send()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        bail!("people search: HTTP {status}");
    }
    #[derive(Deserialize)]
    struct Resp {
        #[serde(default)]
        value: Vec<ShortProfile>,
    }
    Ok(serde_json::from_str::<Resp>(&body)?
        .value
        .into_iter()
        .filter(|p| p.mri.starts_with("8:orgid:") && p.display_name.as_deref().is_some_and(|n| !n.is_empty()))
        .collect())
}
