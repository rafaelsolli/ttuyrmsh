//! `ttuyrmsh tasks`: your task lists (the GUI's, from the cache), one
//! item in full, and what to do to it.

use anyhow::{anyhow, bail, Result};
use serde_json::json;
use ttuyrmsh_core::cache::Cache;
use ttuyrmsh_core::reqwest::Client;
use ttuyrmsh_core::work::Act;
use ttuyrmsh_core::{html, worklists};

pub enum Do {
    Act(Act),
    /// a move by its name, id or where it goes
    Move(String),
}

fn fold(s: &str) -> String {
    s.trim().to_lowercase()
}

pub async fn run(http: &Client, list: Option<&str>, key: Option<&str>, act: Option<Do>, limit: usize, json: bool) -> Result<()> {
    let cache = Cache::open_default()?;
    let all = worklists::lists(&cache);
    if all.is_empty() {
        bail!("no task lists yet: they are made in the GUI's Settings (or a section's +)");
    }
    let pick = |which: &str| worklists::find(&cache, which).ok_or_else(|| anyhow!("no list called \"{which}\"; yours: {}", all.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(", ")));
    let Some(key) = key else {
        let lists = match list {
            Some(l) => vec![pick(l)?],
            None => all.clone(),
        };
        let mut out = Vec::new();
        for l in &lists {
            match worklists::items(http, &cache, &l.id, limit).await {
                Ok((items, _)) if json => out.push(json!({ "list": l.name, "source": l.source, "items": items.iter().map(|i| json!({ "key": i.key, "title": i.title, "status": i.status, "who": i.who, "updated": i.updated.to_rfc3339(), "url": i.url })).collect::<Vec<_>>() })),
                Ok((items, _)) => {
                    println!("{} ({}, {})", l.name, l.source, items.len());
                    for i in items {
                        println!("  {:<22} {:<14} {}", i.key, i.status, i.title);
                    }
                }
                Err(e) if json => out.push(json!({ "list": l.name, "error": format!("{e:#}") })),
                Err(e) => println!("{}: couldn't read it: {e:#}", l.name),
            }
        }
        if json {
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        return Ok(());
    };
    let l = pick(list.ok_or_else(|| anyhow!("which list is it in?"))?)?;
    if let Some(what) = act {
        let act = match what {
            Do::Act(a) => a,
            Do::Move(to) => {
                let moves = worklists::moves(http, &cache, &l.id, key).await?;
                let m = moves
                    .iter()
                    .find(|m| m.id == to)
                    .or_else(|| moves.iter().find(|m| fold(&m.name) == fold(&to) || fold(&m.to) == fold(&to)))
                    .ok_or_else(|| anyhow!("no move \"{to}\" from here; these: {}", moves.iter().map(|m| format!("{} (→ {})", m.name, m.to)).collect::<Vec<_>>().join(", ")))?;
                Act::Move(m.id.clone())
            }
        };
        worklists::act(http, &cache, &l.id, key, &act).await?;
        println!("done: {key}");
        return Ok(());
    }
    let (d, _) = worklists::item(http, &cache, &l.id, key).await?;
    let moves = worklists::moves(http, &cache, &l.id, key).await.unwrap_or_default();
    if json {
        println!("{}", serde_json::to_string_pretty(&json!({ "item": d, "moves": moves }))?);
        return Ok(());
    }
    println!("{} · {}\n{}\n{}", d.key, d.status, d.title, d.url);
    for (k, v) in &d.facts {
        println!("  {k}: {v}");
    }
    let text = html::to_plain(&d.body_html);
    if !text.trim().is_empty() {
        println!("\n{}", text.trim());
    }
    for c in &d.checks {
        println!("  check {:<10} {}", c.state, c.name);
    }
    for r in &d.reviews {
        println!("\n  review: {} {}", r.who, r.state);
    }
    for c in &d.comments {
        println!("\n— {}\n{}", c.who, html::to_plain(&c.html).trim());
    }
    if !moves.is_empty() {
        println!("\nmoves (--move): {}", moves.iter().map(|m| if m.to.is_empty() || m.to == m.name { m.name.clone() } else { format!("{} → {}", m.name, m.to) }).collect::<Vec<_>>().join(" · "));
    }
    Ok(())
}
