//! Your Outlook signatures, as Outlook keeps them in the cloud (its
//! "roaming" signatures, the ones Outlook web, Windows and Mac share):
//! which there are, which goes on new mail and on answers, and making,
//! changing and deleting one. Outlook's own settings service, not a public
//! API (Graph has none for signatures). `token`: Outlook's.
//!
//! What it holds, as Outlook writes it: each signature is two settings of
//! its name under `roaming_signature_list`, its HTML (`htm`) and its text
//! (`txt`); the list of names (`Roaming_Signature_List`, a BlobArray Outlook
//! keeps by itself), and `Roaming_New_Signature` / `Roaming_Reply_Signature`,
//! the names of the defaults.

use anyhow::{bail, Context, Result};
use reqwest::Client;
use serde_json::{json, Value};

use crate::mail::{address, anchor, forget_signatures, Sign, CLOUD_SETTINGS};

/// Your signatures and which are the defaults.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Signatures {
    pub names: Vec<String>,
    /// for new mail
    pub new: Option<String>,
    /// for answers and forwards
    pub reply: Option<String>,
}

/// What a signature says, to make one without writing HTML.
#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Card {
    pub name: String,
    /// job title
    pub role: String,
    pub company: String,
    pub phone: String,
    pub email: String,
    /// a web address
    pub site: String,
    /// lines of its own under the rest (an address, a note)
    pub extra: String,
    /// a picture under it (a logo): a data: URI; it goes as the message's
    /// inline picture when sent
    pub logo: String,
    /// the accent of the name, #rrggbb
    pub color: String,
}

/// The settings service, its call made with what each needs.
fn req(http: &Client, base: &str, method: reqwest::Method, path: &str, token: &str, large: bool) -> Result<reqwest::RequestBuilder> {
    Ok(http
        .request(method, format!("{base}/settings/{path}"))
        .bearer_auth(token)
        .header("X-AnchorMailbox", anchor(token)?)
        .header("Accept", "application/json")
        .header("x-islargesetting", if large { "true" } else { "false" }))
}

async fn answer(r: reqwest::RequestBuilder, what: &str) -> Result<Value> {
    let r = r.send().await.with_context(|| what.to_string())?;
    let status = r.status();
    let text = r.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("{what}: {status} {}", text.chars().take(200).collect::<String>());
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// The first of Outlook's two hosts that answers.
async fn first<F, Fut>(f: F) -> Result<Value>
where
    F: Fn(&'static str) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    let mut last = None;
    for base in CLOUD_SETTINGS {
        match f(base).await {
            Ok(v) => return Ok(v),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("Outlook's settings")))
}

fn setting<'a>(v: &'a Value, name: &str) -> Option<&'a str> {
    v.as_array()?.iter().find(|s| s["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)))?["value"].as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// Outlook's names list: "a,b" (a BlobArray).
fn names_of(list: &str) -> Vec<String> {
    list.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).collect()
}

/// .NET ticks now: the timestamp Outlook stamps on what it writes.
fn ticks() -> i64 {
    chrono::Utc::now().timestamp_millis() * 10_000 + 621_355_968_000_000_000
}

/// Which signatures you have, and the defaults.
pub async fn list(http: &Client, token: &str) -> Result<Signatures> {
    let v = first(|base| async move {
        answer(req(http, base, reqwest::Method::GET, "account?settingname=roaming_signature_list,roaming_new_signature,roaming_reply_signature", token, false)?, "reading your signatures").await
    })
    .await?;
    let mut s = Signatures { names: setting(&v, "roaming_signature_list").map(names_of).unwrap_or_default(), new: setting(&v, "roaming_new_signature").map(str::to_string), reply: setting(&v, "roaming_reply_signature").map(str::to_string) };
    // a default not in the list (an old one) is still yours
    for d in [&s.new, &s.reply].into_iter().flatten().cloned().collect::<Vec<_>>() {
        if !s.names.contains(&d) {
            s.names.push(d);
        }
    }
    Ok(s)
}

/// One signature's HTML, by its name. None when there is none of that name.
pub async fn html(http: &Client, token: &str, name: &str) -> Result<Option<String>> {
    let v = first(|base| async move {
        let mut url = url::Url::parse(&format!("{base}/settings/account")).expect("a fixed url");
        url.query_pairs_mut().append_pair("settingname", name);
        let r = http.get(url).bearer_auth(token).header("X-AnchorMailbox", anchor(token)?).header("Accept", "application/json").header("x-islargesetting", "true");
        answer(r, "reading the signature").await
    })
    .await?;
    Ok(v.as_array().into_iter().flatten().find(|s| s["secondaryKey"].as_str() == Some("htm")).and_then(|s| s["value"].as_str()).map(str::to_string))
}

/// A name Outlook takes: not empty, no comma (its list is "a,b"), not too long.
fn check_name(name: &str) -> Result<&str> {
    let n = name.trim();
    if n.is_empty() {
        bail!("a signature needs a name");
    }
    if n.contains(',') {
        bail!("a signature's name can't have a comma");
    }
    if n.chars().count() > 100 {
        bail!("that name is too long");
    }
    Ok(n)
}

/// Make a signature, or change the one of this name: its HTML, and the
/// text Outlook keeps beside it. Outlook adds it to the list by itself.
pub async fn save(http: &Client, token: &str, name: &str, html: &str) -> Result<()> {
    let name = check_name(name)?;
    let me = address(token).unwrap_or_default();
    let ts = ticks();
    let text = crate::html::to_plain(html).replace('\n', "\r\n");
    let item = |key: &str, value: &str| json!({ "name": name, "itemClass": "", "id": "", "scope": me, "parentSetting": "roaming_signature_list", "secondaryKey": key, "type": "Blob", "timestamp": ts, "metadata": "", "value": value, "isFirstSync": "false", "source": "UserOverride" });
    let body = json!([item("htm", html), item("txt", &text)]);
    first(|base| {
        let body = body.clone();
        async move { answer(req(http, base, reqwest::Method::PATCH, "account", token, true)?.json(&body), "saving the signature").await }
    })
    .await?;
    forget_signatures();
    Ok(())
}

/// Delete a signature (Outlook takes it off the list; a default that was
/// it is cleared).
pub async fn delete(http: &Client, token: &str, name: &str) -> Result<()> {
    let now = list(http, token).await?;
    for (kind, was) in [(Sign::New, &now.new), (Sign::Reply, &now.reply)] {
        if was.as_deref() == Some(name) {
            set_default(http, token, kind, None).await?;
        }
    }
    first(|base| async move {
        let mut url = url::Url::parse(&format!("{base}/settings/account")).expect("a fixed url");
        url.query_pairs_mut().append_pair("settingname", name);
        let r = http.delete(url).bearer_auth(token).header("X-AnchorMailbox", anchor(token)?).header("x-islargesetting", "true").json(&json!({ "name": name }));
        answer(r, "deleting the signature").await
    })
    .await?;
    forget_signatures();
    Ok(())
}

/// Which signature goes on new mail, or on answers; None for none.
pub async fn set_default(http: &Client, token: &str, kind: Sign, name: Option<&str>) -> Result<()> {
    let key = match kind {
        Sign::New => "Roaming_New_Signature",
        Sign::Reply => "Roaming_Reply_Signature",
    };
    let me = address(token).unwrap_or_default();
    let body = json!([{ "name": key, "itemClass": "", "id": "", "scope": me, "parentSetting": "", "secondaryKey": key, "type": "String", "timestamp": ticks(), "metadata": "encoding:utf-8", "value": name.unwrap_or(""), "isFirstSync": "false", "source": "UserOverride" }]);
    first(|base| {
        let body = body.clone();
        async move { answer(req(http, base, reqwest::Method::PATCH, "account", token, false)?.json(&body), "choosing the signature").await }
    })
    .await?;
    forget_signatures();
    Ok(())
}

/// A signature from what it says: the name in its colour and bold, then
/// role · company, then the ways to reach you, each a link, then the extra
/// lines and the logo. Inline styles only (mail readers drop the rest).
pub fn from_card(c: &Card) -> String {
    use crate::html::escape;
    let color = if c.color.len() == 7 && c.color.starts_with('#') && c.color[1..].chars().all(|x| x.is_ascii_hexdigit()) { c.color.as_str() } else { "#1f2937" };
    let font = "font-family:Segoe UI,Helvetica,Arial,sans-serif;font-size:10pt;color:#374151";
    let mut lines = Vec::new();
    if !c.name.trim().is_empty() {
        lines.push(format!("<span style=\"font-size:12pt;font-weight:bold;color:{color}\">{}</span>", escape(c.name.trim())));
    }
    let job: Vec<String> = [&c.role, &c.company].iter().map(|s| s.trim()).filter(|s| !s.is_empty()).map(escape).collect();
    if !job.is_empty() {
        lines.push(job.join(" · "));
    }
    let mut reach = Vec::new();
    let phone = c.phone.trim();
    if !phone.is_empty() {
        let dial: String = phone.chars().filter(|x| x.is_ascii_digit() || *x == '+').collect();
        reach.push(format!("<a href=\"tel:{dial}\" style=\"color:#374151;text-decoration:none\">{}</a>", escape(phone)));
    }
    let email = c.email.trim();
    if !email.is_empty() {
        reach.push(format!("<a href=\"mailto:{0}\" style=\"color:{color};text-decoration:none\">{0}</a>", escape(email)));
    }
    let site = c.site.trim();
    if !site.is_empty() {
        let href = if site.starts_with("http://") || site.starts_with("https://") { site.to_string() } else { format!("https://{site}") };
        let shown = site.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
        reach.push(format!("<a href=\"{}\" style=\"color:{color};text-decoration:none\">{}</a>", escape(&href), escape(shown)));
    }
    if !reach.is_empty() {
        lines.push(reach.join(" | "));
    }
    for l in c.extra.lines().map(str::trim).filter(|l| !l.is_empty()) {
        lines.push(format!("<span style=\"color:#6b7280\">{}</span>", escape(l)));
    }
    let mut out = format!("<div style=\"{font}\">{}</div>", lines.join("<br>"));
    let logo = c.logo.trim();
    if logo.starts_with("data:image/") && logo.contains(";base64,") {
        out.push_str(&format!("<div style=\"margin-top:6px\"><img src=\"{}\" alt=\"\" style=\"max-height:60px;max-width:200px\"></div>", escape(logo)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_reads_as_a_signature() {
        let c = Card { name: "Ana Souza".into(), role: "Engenheira".into(), company: "Acme".into(), phone: "+55 (31) 9999-0000".into(), email: "ana@example.com".into(), site: "example.com".into(), extra: "Rua A, 1\n".into(), color: "#0a66c2".into(), ..Default::default() };
        let h = from_card(&c);
        assert!(h.contains("color:#0a66c2\">Ana Souza</span>"));
        assert!(h.contains("Engenheira · Acme"));
        assert!(h.contains("href=\"tel:+55319999" ));
        assert!(h.contains("href=\"https://example.com\""));
        let plain = crate::html::to_plain(&h);
        assert!(plain.contains("Ana Souza") && plain.contains("Rua A, 1"), "{plain}");
        // a colour that isn't one is not written in
        let bad = from_card(&Card { name: "x".into(), color: "red;x:y".into(), ..Default::default() });
        assert!(!bad.contains("red;"));
        assert!(from_card(&Card { logo: "javascript:x".into(), ..Default::default() }).find("<img").is_none());
    }

    #[test]
    fn names_and_checks() {
        assert_eq!(names_of("a, b,,c"), ["a", "b", "c"]);
        assert!(check_name(" ").is_err() && check_name("a,b").is_err());
        assert_eq!(check_name(" Trabalho ").unwrap(), "Trabalho");
        assert_eq!(setting(&json!([{ "name": "Roaming_New_Signature", "value": " X " }]), "roaming_new_signature"), Some("X"));
    }
}
