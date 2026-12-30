//! The cards apps put under a person's message (a Jira issue's or a GitHub
//! pull request's link, a Figma file…), laid out as the app sent them: for
//! a window that draws them as Teams does. The text clients read the same
//! cards as lines (`Message::card_html`).
//!
//! A card with a piece not drawn here (an input, a table…) gives `None`,
//! and the caller keeps the lines, so nothing of it is lost.

use serde::Serialize;
use serde_json::Value;

use crate::chatsvc::Message;

/// A card, with the app it comes from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppCard {
    pub app: Option<String>,
    /// the app's picture, on Teams' media service only (as every picture here)
    pub icon: Option<String>,
    pub body: Vec<Piece>,
}

/// A piece of a card, and how it sits after the one before it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Piece {
    /// "none", "small", "default", "medium", "large" or "extralarge"
    pub space: String,
    /// a rule before it
    pub rule: bool,
    /// what a `Act::Toggle` names it by
    pub id: Option<String>,
    pub hidden: bool,
    /// "left", "center" or "right"
    pub align: String,
    pub act: Option<Act>,
    #[serde(flatten)]
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum What {
    /// HTML, to sanitize before it is shown
    Text { html: String, size: String, bold: bool, subtle: bool, color: String, lines: Option<u64> },
    /// sizes in px, when the card gives them
    Image { src: String, alt: String, size: String, width: Option<u32>, height: Option<u32>, person: bool },
    Facts { facts: Vec<(String, String)> },
    Columns { columns: Vec<Piece> },
    /// a container, or a column with its `width`: "auto", "stretch", px
    /// ("34px") or a share of the row ("2")
    Box { items: Vec<Piece>, width: String, middle: String, back: Option<String>, min_height: Option<u32> },
    Buttons { buttons: Vec<Button> },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Button {
    pub title: String,
    pub positive: bool,
    /// `None`: it only works in Teams
    pub act: Option<Act>,
}

/// What a click does here.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Act {
    Open { url: String },
    /// shows or hides pieces by their id; `None` turns each around
    Toggle { targets: Vec<(String, Option<bool>)> },
}

impl Message {
    /// The Adaptive Cards in `properties.cards`, laid out: all of them, or
    /// `None` when there is none, or one can't all be drawn.
    pub fn app_cards(&self) -> Option<Vec<AppCard>> {
        let cards: Vec<AppCard> = self
            .shown_cards()
            .iter()
            .filter(|c| c["contentType"].as_str().is_some_and(|t| t.ends_with(".adaptive")))
            .map(app_card)
            .collect::<Option<_>>()?;
        (!cards.is_empty()).then_some(cards)
    }
}

fn app_card(c: &Value) -> Option<AppCard> {
    let content = &c["content"];
    let mut body = pieces(&content["body"])?;
    if let Some(buttons) = buttons(&content["actions"]) {
        body.push(piece(content, What::Buttons { buttons }));
    }
    if body.is_empty() {
        return None;
    }
    Some(AppCard { app: c["appName"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string), icon: picture(&c["appIcon"]), body })
}

fn picture(v: &Value) -> Option<String> {
    v.as_str().filter(|u| crate::media::is_teams_media(u)).map(str::to_string)
}

fn low(v: &Value) -> String {
    v.as_str().unwrap_or("").to_ascii_lowercase()
}

fn or(s: String, d: &str) -> String {
    if s.is_empty() { d.to_string() } else { s }
}

/// "30px" (or 30) in px.
fn px(v: &Value) -> Option<u32> {
    let n = v.as_u64().or_else(|| v.as_str()?.trim().strip_suffix("px")?.trim().parse().ok())?;
    u32::try_from(n).ok().filter(|n| (1..=2000).contains(n))
}

/// Whether a piece for some widths of the card is for ours: Teams'
/// "standard", what a chat gives.
fn fits(v: &Value) -> bool {
    let w = low(&v["targetWidth"]);
    match w.split_once(':') {
        Some(("atleast", at)) => at != "wide",
        Some(("atmost", at)) => matches!(at, "standard" | "wide"),
        _ => w.is_empty() || w == "standard",
    }
}

fn piece(v: &Value, what: What) -> Piece {
    Piece {
        space: or(low(&v["spacing"]), "default"),
        rule: v["separator"].as_bool() == Some(true),
        id: v["id"].as_str().filter(|i| !i.is_empty()).map(str::to_string),
        hidden: v["isVisible"].as_bool() == Some(false),
        align: or(low(&v["horizontalAlignment"]), "left"),
        act: act(&v["selectAction"]),
        what,
    }
}

/// `None`: one of them can't be drawn.
fn pieces(v: &Value) -> Option<Vec<Piece>> {
    let mut out = Vec::new();
    for x in v.as_array().into_iter().flatten().filter(|x| fits(x)) {
        let hidden = x["isVisible"].as_bool() == Some(false);
        // hidden with no name: nothing can ever show it
        if hidden && x["id"].as_str().is_none_or(str::is_empty) {
            continue;
        }
        match drawn(x) {
            Some(what) => out.extend(what.map(|w| piece(x, w))),
            None if hidden => {}
            None => return None,
        }
    }
    Some(out)
}

/// A piece's own part: `None` when it can't be drawn, `Some(None)` when
/// there is nothing to draw.
fn drawn(v: &Value) -> Option<Option<What>> {
    let text = |html: String| What::Text {
        html,
        size: or(low(&v["size"]), "default"),
        bold: low(&v["weight"]) == "bolder",
        subtle: v["isSubtle"].as_bool() == Some(true),
        color: or(low(&v["color"]), "default"),
        // one that doesn't wrap is one line
        lines: v["maxLines"].as_u64().filter(|n| *n > 0).or((v["type"] == "TextBlock" && v["wrap"].as_bool() != Some(true)).then_some(1)),
    };
    Some(match v["type"].as_str()? {
        "TextBlock" => v["text"].as_str().filter(|t| !t.trim().is_empty()).map(|t| text(crate::html::from_markdown(t))),
        "RichTextBlock" => {
            let mut html = String::new();
            for i in v["inlines"].as_array().into_iter().flatten() {
                let t = crate::html::escape(i.as_str().or_else(|| i["text"].as_str()).unwrap_or(""));
                let t = if low(&i["weight"]) == "bolder" { format!("<b>{t}</b>") } else { t };
                html.push_str(&match act(&i["selectAction"]) {
                    Some(Act::Open { url }) => format!("<a href=\"{}\">{t}</a>", crate::html::escape(&url)),
                    _ => t,
                });
            }
            (!html.trim().is_empty()).then(|| text(format!("<p>{html}</p>")))
        }
        "Image" => {
            let alt = v["altText"].as_str().unwrap_or("").trim().to_string();
            picture(&v["url"]).map(|src| What::Image {
                src,
                alt,
                size: or(low(&v["size"]), "auto"),
                width: px(&v["width"]),
                height: px(&v["height"]),
                person: low(&v["style"]) == "person",
            })
        }
        "Media" => {
            let url = v["sources"][0]["url"].as_str().filter(|u| u.starts_with("https://"));
            url.map(|u| What::Buttons { buttons: vec![Button { title: "▶".into(), positive: false, act: Some(Act::Open { url: u.to_string() }) }] })
        }
        "FactSet" => {
            let s = |v: &Value| v.as_str().unwrap_or("").to_string();
            let facts: Vec<_> = v["facts"].as_array().into_iter().flatten().map(|f| (s(&f["title"]), s(&f["value"]))).collect();
            (!facts.is_empty()).then_some(What::Facts { facts })
        }
        "ActionSet" => buttons(&v["actions"]).map(|buttons| What::Buttons { buttons }),
        "Container" => container(v)?,
        "ColumnSet" => {
            let mut columns = Vec::new();
            for c in v["columns"].as_array().into_iter().flatten().filter(|c| fits(c)) {
                // one with nothing in it still takes its place
                let what = container(c)?.unwrap_or(What::Box { items: Vec::new(), width: width(c), middle: String::new(), back: None, min_height: None });
                columns.push(piece(c, what));
            }
            (!columns.is_empty()).then_some(What::Columns { columns })
        }
        _ => return None,
    })
}

fn width(v: &Value) -> String {
    match &v["width"] {
        Value::Number(n) => n.to_string(),
        w => {
            let w = low(w);
            let ok = w == "auto" || w.trim_end_matches("px").parse::<f64>().is_ok_and(|n| n > 0.0 && n <= 2000.0);
            if ok { w } else { "stretch".into() }
        }
    }
}

fn container(v: &Value) -> Option<Option<What>> {
    let items = pieces(&v["items"])?;
    let back = picture(&v["backgroundImage"]).or_else(|| picture(&v["backgroundImage"]["url"]));
    if items.is_empty() && back.is_none() {
        return Some(None);
    }
    Some(Some(What::Box { items, width: width(v), middle: low(&v["verticalContentAlignment"]), back, min_height: px(&v["minHeight"]) }))
}

fn buttons(v: &Value) -> Option<Vec<Button>> {
    let list: Vec<Button> = v
        .as_array()?
        .iter()
        .filter_map(|a| {
            Some(Button {
                title: a["title"].as_str().map(str::trim).filter(|t| !t.is_empty())?.to_string(),
                positive: low(&a["style"]) == "positive",
                act: act(a),
            })
        })
        .collect();
    (!list.is_empty()).then_some(list)
}

fn act(a: &Value) -> Option<Act> {
    match a["type"].as_str()? {
        "Action.OpenUrl" => a["url"].as_str().filter(|u| u.starts_with("https://")).map(|u| Act::Open { url: u.to_string() }),
        "Action.ToggleVisibility" => {
            let targets: Vec<_> = a["targetElements"]
                .as_array()?
                .iter()
                .filter_map(|t| Some((t.as_str().or_else(|| t["elementId"].as_str())?.to_string(), t["isVisible"].as_bool())))
                .collect();
            (!targets.is_empty()).then_some(Act::Toggle { targets })
        }
        _ => None,
    }
}

impl AppCard {
    /// Its HTML through `html` and its pictures through `src`: what a page
    /// needs before it shows them.
    pub fn for_page(mut self, html: &dyn Fn(&str) -> String, src: &dyn Fn(&str) -> String) -> Self {
        fn each(list: &mut [Piece], html: &dyn Fn(&str) -> String, src: &dyn Fn(&str) -> String) {
            for p in list {
                match &mut p.what {
                    What::Text { html: h, .. } => *h = html(h),
                    What::Image { src: s, .. } => *s = src(s),
                    What::Columns { columns } => each(columns, html, src),
                    What::Box { items, back, .. } => {
                        *back = back.as_deref().map(src);
                        each(items, html, src);
                    }
                    What::Facts { .. } | What::Buttons { .. } => {}
                }
            }
        }
        self.icon = self.icon.as_deref().map(src);
        each(&mut self.body, html, src);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn msg(body: Value) -> Message {
        let cards = json!([{ "contentType": "application/vnd.microsoft.card.adaptive", "appName": "Jira",
            "appIcon": "https://br-prod.asyncgw.teams.microsoft.com/urlp/v1/url/content?url=x", "content": { "type": "AdaptiveCard", "body": body } }]);
        serde_json::from_value(json!({ "id": "1", "messagetype": "RichText/Html", "content": "<p>oi</p>", "properties": { "cards": cards.to_string() } })).unwrap()
    }

    #[test]
    fn an_issue_is_laid_out() {
        let pic = "https://br-prod.asyncgw.teams.microsoft.com/urlp/v1/url/content?url=bug.png";
        let m = msg(json!([
            { "type": "ColumnSet", "columns": [
                { "type": "Column", "width": "34px", "items": [{ "type": "Image", "url": pic, "width": "30px", "height": "30px" }] },
                { "type": "Column", "width": "stretch", "items": [{ "type": "TextBlock", "text": "[AB-1: Fix](https://x.example/AB-1)", "weight": "bolder", "wrap": true, "maxLines": 2 }] },
                { "type": "Column", "targetWidth": "atMost:narrow", "items": [{ "type": "TextBlock", "text": "narrow" }] },
            ] },
            { "type": "ActionSet", "actions": [
                { "type": "Action.Submit", "title": "Comment", "style": "positive", "data": {} },
                { "type": "Action.OpenUrl", "title": "Open", "url": "https://x.example/AB-1" },
                { "type": "Action.OpenUrl", "title": "Bad", "url": "javascript:1" },
            ] },
            { "type": "TextBlock", "text": "more", "id": "more", "isVisible": false },
            { "type": "TextBlock", "text": "never", "isVisible": false },
        ]));
        let card = m.app_cards().unwrap().remove(0).for_page(&|h| h.to_uppercase(), &|s| format!("media:{}", s.len()));
        assert_eq!(card.app.as_deref(), Some("Jira"));
        assert!(card.icon.unwrap().starts_with("media:"));
        assert_eq!(card.body.len(), 3);
        let What::Columns { columns } = &card.body[0].what else { panic!() };
        assert_eq!(columns.len(), 2);
        let What::Box { items, width, .. } = &columns[0].what else { panic!() };
        assert_eq!(width, "34px");
        assert!(matches!(&items[0].what, What::Image { src, width: Some(30), .. } if *src == format!("media:{}", pic.len())));
        let What::Box { items, .. } = &columns[1].what else { panic!() };
        assert!(matches!(&items[0].what, What::Text { html, bold: true, lines: Some(2), .. } if html.starts_with("<P><A")));
        let What::Buttons { buttons } = &card.body[1].what else { panic!() };
        assert_eq!(buttons.iter().map(|b| b.act.is_some()).collect::<Vec<_>>(), [false, true, false]);
        assert!(buttons[0].positive && card.body[2].hidden);
    }

    #[test]
    fn what_cant_be_drawn_keeps_its_lines() {
        assert_eq!(msg(json!([{ "type": "TextBlock", "text": "a" }, { "type": "Input.Text", "id": "x" }])).app_cards(), None);
        assert_eq!(msg(json!([])).app_cards(), None);
        // a picture outside Teams' media service is not fetched
        assert_eq!(msg(json!([{ "type": "Image", "url": "https://evil.example/p.png" }])).app_cards(), None);
    }
}
