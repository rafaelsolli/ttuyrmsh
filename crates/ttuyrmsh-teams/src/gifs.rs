//! GIFs, as the picker of Teams' own box finds them: the middle tier asks
//! Giphy for us, so there is no key of ours and the organization's rules
//! hold. A message only has the GIF's address on Giphy. (The request is
//! known from rusty-teams' `chatsvc/src/gifs.rs`, MIT.)

use anyhow::{bail, Context, Result};
use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Value};

use crate::session::Session;

/// How many a search brings, as Teams.
const MOST: &str = "27";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Gif {
    pub url: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    /// A small one that moves too, for the picker.
    pub preview: String,
}

/// Whether `url` is a picture on Giphy, the only ones sent as a GIF.
pub fn is_gif(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https" && u.username().is_empty() && u.port().is_none() && u.host_str().is_some_and(|h| h == "giphy.com" || h.ends_with(".giphy.com"))
    })
}

/// The GIFs for `q`; with nothing in it, what is trending. `None`: the
/// organization has GIFs turned off (403).
pub async fn search(http: &Client, session: &Session, q: &str, lang: &str) -> Result<Option<Vec<Gif>>> {
    let resp = http
        .post(format!("{}/beta/commands/com.microsoft.teamspace.inputextension.giphy/execute?version=1.0", session.middle_tier_url()))
        .bearer_auth(&session.access_token)
        .header("X-Skypetoken", &session.skype_token)
        .header("Accept", "application/json")
        .json(&body(q, lang))
        .send()
        .await?;
    let status = resp.status();
    if status == reqwest::StatusCode::FORBIDDEN {
        return Ok(None);
    }
    let text = resp.text().await?;
    if !status.is_success() {
        bail!("GIF search: HTTP {status}");
    }
    parse(&serde_json::from_str(&text).context("GIF search: bad JSON")?).map(Some)
}

fn body(q: &str, lang: &str) -> Value {
    json!([
        { "name": "query", "value": q },
        { "name": "rating", "value": "g" },
        { "name": "limit", "value": MOST },
        { "name": "lang", "value": lang },
    ])
}

fn parse(v: &Value) -> Result<Vec<Gif>> {
    let list = v.pointer("/result/0/result").and_then(Value::as_array).context("GIF search: not the answer we know")?;
    Ok(list.iter().filter_map(gif).collect())
}

fn gif(v: &Value) -> Option<Gif> {
    let field = |name: &str| v["fieldValues"].as_array()?.iter().find(|f| f["fieldName"] == name)?["fieldValue"].as_str();
    let size = |name: &str| field(name)?.parse::<u32>().ok().filter(|&n| n > 0);
    let url = v["composeValue"].as_str().filter(|u| is_gif(u))?;
    Some(Gif {
        url: url.to_string(),
        title: field("title").unwrap_or_default().to_string(),
        width: size("width")?,
        height: size("height")?,
        preview: field("previewImageFW").or_else(|| field("previewImage")).filter(|u| is_gif(u)).unwrap_or(url).to_string(),
    })
}

/// A GIF in a message, as Teams writes it; some of its apps leave the size
/// out.
pub fn html(url: &str, size: Option<(u32, u32)>, title: &str) -> String {
    let size = size.map(|(w, h)| format!(r#" width="{w}" height="{h}""#)).unwrap_or_default();
    format!(
        r#"<img src="{}"{size} alt="{}" itemtype="http://schema.skype.com/Giphy">"#,
        crate::html::escape(url),
        crate::html::escape(title),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(url: &str, fields: &[(&str, &str)]) -> Value {
        let fields: Vec<Value> = fields.iter().map(|(k, v)| json!({ "fieldName": k, "fieldValue": v })).collect();
        json!({ "composeType": "Image", "composeValue": url, "fieldValues": fields })
    }

    #[test]
    fn what_is_asked() {
        let b = body("parabéns", "pt");
        assert_eq!(b[0], json!({ "name": "query", "value": "parabéns" }));
        assert_eq!(b[3], json!({ "name": "lang", "value": "pt" }));
    }

    #[test]
    fn what_is_found() {
        let a = "https://media0.giphy.com/media/a/giphy.gif";
        let v = json!({ "result": [{ "result": [
            entry(a, &[("title", "Oi GIF"), ("width", "358"), ("height", "360"), ("previewImageFW", "https://media0.giphy.com/media/a/200w.gif")]),
            entry(a, &[("title", "no size")]),
            entry("https://evil.example/a.gif", &[("width", "1"), ("height", "1")]),
            entry(a, &[("width", "10"), ("height", "20"), ("previewImageFW", "https://evil.example/p.gif")]),
        ] }] });
        let found = parse(&v).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], Gif { url: a.into(), title: "Oi GIF".into(), width: 358, height: 360, preview: "https://media0.giphy.com/media/a/200w.gif".into() });
        assert_eq!(found[1].preview, a);
        assert!(parse(&json!({ "result": [{ "result": [] }] })).unwrap().is_empty());
        // another shape is an error, not "nothing found"
        assert!(parse(&json!({ "value": [] })).is_err());
    }

    #[test]
    fn only_giphys_pictures() {
        assert!(is_gif("https://media2.giphy.com/media/a/giphy.gif?cid=1"));
        for bad in ["http://media2.giphy.com/a.gif", "https://giphy.com.evil.io/a.gif", "https://evilgiphy.com/a.gif", "https://a@media.giphy.com/a.gif", "javascript:x()", ""] {
            assert!(!is_gif(bad), "{bad}");
        }
    }

    #[test]
    fn as_teams_writes_it() {
        assert_eq!(
            html("https://media0.giphy.com/a.gif?x=1&y=2", Some((20, 10)), r#"Say "hi""#),
            r#"<img src="https://media0.giphy.com/a.gif?x=1&amp;y=2" width="20" height="10" alt="Say &quot;hi&quot;" itemtype="http://schema.skype.com/Giphy">"#
        );
    }

    /// Asks the real service, with the account signed in here:
    /// `cargo test --profile fast -p ttuyrmsh-teams -- --ignored gifs_for_real --nocapture`.
    /// Prints counts and shapes only.
    #[tokio::test]
    #[ignore]
    async fn gifs_for_real() {
        let http = Client::new();
        let mut s = Session::load().unwrap();
        s.ensure_fresh(&http).await.unwrap();
        for (what, q, lang) in [("trending", "", "pt"), ("a search", "parabéns", "pt"), ("no match", "zzqxjkvvw", "en")] {
            match search(&http, &s, q, lang).await {
                Ok(Some(l)) => println!("{what}: {} GIFs, with a preview of their own: {}", l.len(), l.iter().filter(|g| g.preview != g.url).count()),
                Ok(None) => println!("{what}: turned off by the organization"),
                Err(e) => println!("{what}: {e:#}"),
            }
        }
    }
}
