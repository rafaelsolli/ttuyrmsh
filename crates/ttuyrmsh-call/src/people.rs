//! What the roster tells of each person in a call beside their camera:
//! microphone, raised hand, spotlight, and the sources their voice comes
//! as (the mixer names whom it mixes in, packet by packet).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::Value;

const HAND: &str = "raiseHands";
const SPOTLIGHT: &str = "spotlight";
/// Someone who pauses between words still speaks.
const PAUSE: Duration = Duration::from_millis(1200);

/// Something someone published in the meeting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub id: String,
    /// its place in the queue: whose hand went up first
    pub rank: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seat {
    pub muted: bool,
    /// someone else turned it off
    pub server_muted: bool,
    pub hand: Option<Published>,
    pub spotlight: bool,
    pub voices: Vec<u32>,
}

/// Everyone in the call, us too, by mri.
pub type Seats = BTreeMap<String, Seat>;

/// Takes a roster update in (a full one or a delta).
pub fn take(seats: &mut Seats, body: &Value) {
    let Some(all) = body["participants"].as_object() else { return };
    if body["type"] == "MultiPartyEndpoint" {
        seats.clear();
    }
    for (mri, p) in all {
        let endpoints: Vec<&Value> = p["endpoints"].as_object().into_iter().flat_map(|e| e.values()).collect();
        let in_call: Vec<&Value> = endpoints.iter().copied().filter(|e| e.get("call").is_some()).collect();
        let had = seats.get(mri).cloned();
        if in_call.is_empty() {
            // a short update of someone who stays has no endpoints
            if p.get("endpoints").is_some_and(|e| !e.is_null()) || p["state"].as_str().is_some_and(|s| s != "active") || had.is_none() {
                seats.remove(mri);
                continue;
            }
        }
        let mut seat = had.unwrap_or_default();
        if !in_call.is_empty() {
            let audio = |e: &Value| e["call"]["mediaStreams"].as_array().into_iter().flatten().filter(|m| m["type"] == "audio").cloned().collect::<Vec<_>>();
            let server = |e: &Value| audio(e).iter().any(|m| m["serverMuted"] == true);
            seat.server_muted = in_call.iter().any(|e| server(e));
            // on two devices: muted when both are
            seat.muted = in_call.iter().all(|e| e["endpointState"]["state"]["isMuted"] == true || server(e));
            seat.voices = in_call.iter().flat_map(|e| audio(e)).filter_map(|m| m["sourceId"].as_u64().or_else(|| m["sourceId"].as_str()?.parse().ok())).filter_map(|n| u32::try_from(n).ok()).collect();
        }
        let published = |kind: &str| {
            std::iter::once(p).chain(endpoints.iter().copied()).flat_map(|h| h["publishedStates"].as_array().into_iter().flatten()).find(|s| s["stateType"] == kind).and_then(|s| {
                let id = s["stateId"].as_str().map(str::to_string).or_else(|| s["stateId"].as_u64().map(|n| n.to_string()))?;
                Some(Published { id, rank: s["typeRank"].as_u64().unwrap_or(u64::MAX) })
            })
        };
        seat.hand = published(HAND);
        seat.spotlight = published(SPOTLIGHT).is_some();
        seats.insert(mri.clone(), seat);
    }
}

/// Who speaks, steadier than the packets say.
#[derive(Default)]
pub struct Speaking {
    last: BTreeMap<String, Instant>,
    told: Vec<String>,
}

impl Speaking {
    /// `heard` speak now: who does, when that changes.
    pub fn hear(&mut self, heard: impl IntoIterator<Item = String>, now: Instant) -> Option<Vec<String>> {
        for mri in heard {
            self.last.insert(mri, now);
        }
        self.last.retain(|_, t| now.duration_since(*t) <= PAUSE);
        let who: Vec<String> = self.last.keys().cloned().collect();
        (who != self.told).then(|| {
            self.told = who.clone();
            who
        })
    }
}

/// Reactions someone sent (the `receiveMessage` callback): (mri, name).
pub fn reactions(body: &Value) -> Vec<(String, String)> {
    let items: Vec<&Value> = body["messageContent"].as_array().map_or_else(|| vec![body], |a| a.iter().collect());
    items
        .into_iter()
        .filter(|i| i["type"] == "Reaction")
        .flat_map(|i| {
            let who = i["from"]["id"].as_str().or_else(|| body["from"]["id"].as_str()).unwrap_or_default().to_string();
            i["payload"]["values"].as_array().into_iter().flatten().filter_map(move |v| Some((who.clone(), v["name"].as_str()?.to_string())))
        })
        .filter(|(who, name)| !who.is_empty() && !name.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn person(muted: bool, server: bool, voice: u32) -> Value {
        json!({ "state": "active", "endpoints": { "e": { "call": { "mediaStreams": [{ "type": "audio", "sourceId": voice, "serverMuted": server }, { "type": "video", "sourceId": 9 }] }, "endpointState": { "state": { "isMuted": muted } } } } })
    }

    #[test]
    fn microphones_and_hands_from_the_roster() {
        let mut seats = Seats::new();
        let mut ana = person(false, false, 40);
        ana["publishedStates"] = json!([{ "stateType": "raiseHands", "stateId": "s-1", "typeRank": 2 }]);
        take(&mut seats, &json!({ "type": "MultiPartyEndpoint", "participants": { "ana": ana, "bia": person(true, false, 41), "caio": person(false, true, 42), "lobby": { "endpoints": { "e": { "lobby": {} } } } } }));
        assert_eq!(seats.keys().collect::<Vec<_>>(), ["ana", "bia", "caio"]);
        assert_eq!(seats["ana"], Seat { voices: vec![40], hand: Some(Published { id: "s-1".into(), rank: 2 }), ..Default::default() });
        assert!(seats["bia"].muted && !seats["bia"].server_muted);
        assert!(seats["caio"].muted && seats["caio"].server_muted);
        // the hand comes down in a short update; the microphone stays known
        take(&mut seats, &json!({ "type": "Delta", "participants": { "ana": { "state": "active", "version": 2 }, "bia": { "state": "inactive" } } }));
        assert_eq!(seats["ana"], Seat { voices: vec![40], ..Default::default() });
        assert!(!seats.contains_key("bia"));
    }

    #[test]
    fn a_pause_is_still_speaking() {
        let (mut s, t) = (Speaking::default(), Instant::now());
        let at = |ms| t + Duration::from_millis(ms);
        assert_eq!(s.hear(["ana".to_string()], at(0)), Some(vec!["ana".into()]));
        assert_eq!(s.hear([], at(900)), None);
        assert_eq!(s.hear(["bia".to_string()], at(1000)), Some(vec!["ana".into(), "bia".into()]));
        assert_eq!(s.hear([], at(1500)), Some(vec!["bia".into()]));
        assert_eq!(s.hear([], at(3000)), Some(vec![]));
    }

    #[test]
    fn a_reaction_comes_with_who_sent_it() {
        let v = json!({ "from": { "id": "8:orgid:ana" }, "messageContent": [{ "type": "Reaction", "payload": { "values": [{ "name": "heart", "count": 1 }] } }, { "type": "Other" }] });
        assert_eq!(reactions(&v), [("8:orgid:ana".to_string(), "heart".to_string())]);
        assert!(reactions(&json!({ "type": "Other" })).is_empty());
    }
}
