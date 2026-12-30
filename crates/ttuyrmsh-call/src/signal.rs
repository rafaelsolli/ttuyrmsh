//! Call signaling: Teams' conversation service (through its flight proxy),
//! as Teams web speaks it. Mapped by rusty-teams (crates/calling/src/signaling.rs,
//! MIT): request bodies and headers follow its captures.
//!
//! A call is a conversation (`epconv`) with call legs. The service answers
//! by calling back URLs we invent under our push endpoint's public path
//! (`<surl>callAgent/<call id>/<tag>/<call|conversation>/<event>/`), which
//! arrive on the push socket ([`crate::callbacks`]).

use std::collections::BTreeMap;

use anyhow::{anyhow, bail, Context, Result};
use reqwest::Client;
use serde_json::{json, Map, Value};

use crate::log::Log;

/// Where conversations are made.
pub const EPCONV_URL: &str = "https://api-emea.flightproxy.teams.microsoft.com/api/v2/epconv";
/// Teams' test call: a bot that records you and plays it back.
pub const ECHO_BOT_MRI: &str = "28:cf28171e-fcfd-47e4-a1d6-79460b0b3ca0";
/// Calls' own hosts (`*.skype.com`) are reached through this proxy.
const FLIGHTPROXY_EP: &str = "https://api.flightproxy.teams.microsoft.com/api/v2/ep";
const CLIENT_HEADER: &str = "SkypeSpaces/1415/26091712213/os=windows; osVer=NT 10.0; deviceType=computer; browser=chrome; browserVer=155.0.0.0/TsCallingVersion=2026.36.01.5/Ovb=97a9cc3f0dd74681da27f28dfcebcf05da30ef6e";
const PLATFORM_NAME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/155.0.0.0 Safari/537.36";
pub const SDP_CONTENT_TYPE: &str = "application/sdp-ngc-1.0";
const ENDPOINT_CAPABILITIES: u64 = 73463;
const CLIENT_ENDPOINT_CAPABILITIES: u64 = 47150826;
const CONVERSATION_LINKS: [&str; 11] = [
    "conversationEnd",
    "conversationUpdate",
    "localParticipantUpdate",
    "addParticipantSuccess",
    "addParticipantFailure",
    "addModalitySuccess",
    "addModalityFailure",
    "confirmUnmute",
    "receiveMessage",
    "contentSharingUpdate",
    "contentSharingEnd",
];
/// What we hear of a meeting before its media.
const SUBSCRIBE_LINKS: [&str; 6] =
    ["conversationEnd", "conversationUpdate", "localParticipantUpdate", "addParticipantSuccess", "addParticipantFailure", "receiveMessage"];
const CALL_LINKS: [&str; 5] = ["progress", "mediaAnswer", "acceptance", "redirection", "end"];

/// Us in a call.
#[derive(Debug, Clone)]
pub struct Participant {
    pub mri: String,
    pub display_name: String,
    /// the push endpoint's id
    pub endpoint_id: String,
    pub participant_id: String,
}

impl Participant {
    pub fn wire(&self) -> Value {
        json!({
            "id": self.mri,
            "displayName": self.display_name,
            "endpointId": self.endpoint_id,
            "participantId": self.participant_id,
            "languageId": "en-us",
        })
    }
}

/// The callback URLs of one call, under the push endpoint's public path.
#[derive(Debug, Clone)]
pub struct CallbackLinks {
    base: String,
    pub call_id: String,
}

impl CallbackLinks {
    pub fn new(surl: &str, call_id: &str) -> Self {
        CallbackLinks { base: format!("{}/", surl.trim_end_matches('/')), call_id: call_id.to_string() }
    }

    fn link(&self, scope: &str, event: &str) -> String {
        let tag: String = crate::random_hex(4);
        format!("{}callAgent/{}/{tag}/{scope}/{event}/", self.base, self.call_id)
    }

    pub fn conversation(&self, event: &str) -> String {
        self.link("conversation", event)
    }

    pub fn call(&self, event: &str) -> String {
        self.link("call", event)
    }
}

/// A conversation the service made: who controls it, and its links
/// (`addParticipantAndModality`, `leave`…).
#[derive(Debug, Clone, Default)]
pub struct Conversation {
    pub controller: String,
    pub links: BTreeMap<String, String>,
    /// who is in it as we came in (a meeting's join answers with it):
    /// the roster updates after that are only what changed
    pub roster: Value,
}

impl Conversation {
    pub fn link(&self, name: &str) -> Result<&str> {
        self.links.get(name).map(String::as_str).ok_or_else(|| anyhow!("the call has no '{name}' link"))
    }
}

fn conversation_of(v: &Value) -> Result<Conversation> {
    let controller = v["conversationController"].as_str().ok_or_else(|| anyhow!("call: no conversation in the answer"))?.to_string();
    Ok(Conversation { controller, links: string_links(&v["links"]), roster: v["roster"].clone() })
}

fn string_links(v: &Value) -> BTreeMap<String, String> {
    v.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()
}

fn link_map(names: &[&str], make: impl Fn(&str) -> String) -> Map<String, Value> {
    names.iter().map(|n| (n.to_string(), Value::String(make(n)))).collect()
}

/// A meeting, as its join link names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meeting {
    pub thread: String,
    pub tenant: String,
    pub organizer: String,
}

impl Meeting {
    /// `https://<host>/l/meetup-join/<thread>/0?context={"Tid":…,"Oid":…}`
    pub fn from_join_url(url: &str) -> Option<Meeting> {
        let url = reqwest::Url::parse(url).ok()?;
        let thread = ttuyrmsh_teams::calendar::meeting_chat(url.as_str())?;
        let context = url.query_pairs().find(|(k, _)| k == "context")?.1.into_owned();
        let context: Value = serde_json::from_str(&context).ok()?;
        Some(Meeting { thread, tenant: context["Tid"].as_str()?.to_string(), organizer: context["Oid"].as_str()?.to_string() })
    }

    fn chat(&self) -> Value {
        json!({ "threadId": self.thread, "messageId": "0" })
    }

    fn info(&self) -> Value {
        json!({ "tenantId": self.tenant, "organizerId": self.organizer })
    }
}

/// What we call: Teams' test bot, people, or a meeting we join.
pub enum Target<'a> {
    Echo,
    /// a 1:1 call: their MRI and name. From computer to computer, as Teams'
    /// own: no chat is named, and the offer says where to reach us
    Person(&'a (String, String)),
    Meeting(&'a Meeting),
}

/// What a call carries, as Teams names it: our camera adds Video; without
/// a share of our own we view others' (as the web client).
pub fn modalities(video: bool) -> Vec<&'static str> {
    if video { vec!["Audio", "Video", "ScreenViewer"] } else { vec!["Audio"] }
}

/// The body that starts a call (`POST epconv`).
pub fn epconv_body(from: &Participant, callbacks: &CallbackLinks, target: &Target, offer_sdp: &str, media_leg_id: &str, video: bool) -> Value {
    let to: Vec<Value> = match target {
        Target::Person((id, name)) => vec![json!({ "id": id, "displayName": name })],
        Target::Echo | Target::Meeting(_) => Vec::new(),
    };
    let mut request = json!({
        "conversationType": null,
        "subject": null,
        "suppressDialout": to.is_empty(),
        "roster": { "type": "Delta", "rosterUpdate": callbacks.conversation("rosterUpdate") },
        "properties": {
            "allowConversationWithoutHost": true,
            "enableGroupCallEventMessages": true,
            "enableGroupCallUpgradeMessage": false,
            "enableGroupCallMeetupGeneration": false,
        },
        "links": link_map(&CONVERSATION_LINKS, |n| callbacks.conversation(n)),
    });
    if matches!(target, Target::Echo) {
        request["scenario"] = json!("UserInitiatedTestCall");
    }
    let group_chat = match target {
        Target::Meeting(m) => m.chat(),
        Target::Echo | Target::Person(_) => Value::Null,
    };
    let meeting_info = match target {
        Target::Meeting(m) => m.info(),
        _ => Value::Null,
    };
    let mut media_content = json!({
        "contentType": SDP_CONTENT_TYPE,
        "blob": offer_sdp,
        "clientLocation": "BR",
        "mediaLegId": media_leg_id,
    });
    if matches!(target, Target::Person(_)) {
        media_content["requiredFeatures"] = json!("nonByPass");
    } else {
        media_content["mediaDescriptions"] = json!({ "descriptions": [], "requestId": 1 });
    }
    json!({
        "conversationRequest": request,
        "contentSharing": null,
        "participants": { "from": from.wire(), "to": to },
        "capabilities": null,
        "endpointCapabilities": ENDPOINT_CAPABILITIES,
        "clientEndpointCapabilities": CLIENT_ENDPOINT_CAPABILITIES,
        "endpointMetadata": { "holographicCapabilities": 3 },
        "groupContext": null,
        "groupChat": group_chat,
        "meetingInfo": meeting_info,
        "meetingData": null,
        "endpointState": {
            "endpointStateSequenceNumber": 2,
            "endpointProperties": { "additionalEndpointProperties": { "infoShownInReportMode": "FullInformation" } },
        },
        "callInvitation": {
            "callModalities": modalities(video),
            "replaces": null,
            "transferor": null,
            "clientTransferContext": null,
            "customContext": null,
            "links": link_map(&CALL_LINKS, |n| callbacks.call(n)),
            "clientContentForMediaController": {
                "controlVideoStreaming": callbacks.call("controlVideoStreaming"),
                "csrcInfo": callbacks.call("csrcInfo"),
            },
            "pstnContent": { "emergencyCallCountry": "", "platformName": PLATFORM_NAME, "publicApiCall": false },
            "emergencyContent": null,
            "mediaContent": media_content,
        },
    })
}

/// The body that opens a meeting's conversation before joining its call
/// (`POST epconv`; the join goes to the controller it answers).
pub fn subscribe_body(from: &Participant, callbacks: &CallbackLinks, meeting: &Meeting) -> Value {
    json!({
        "conversationRequest": {
            "roster": { "type": "Delta", "rosterUpdate": callbacks.conversation("rosterUpdate") },
            "properties": {
                "allowConversationWithoutHost": true,
                "enableGroupCallEventMessages": true,
                "enableGroupCallUpgradeMessage": false,
                "enableGroupCallMeetupGeneration": false,
            },
            "links": link_map(&SUBSCRIBE_LINKS, |n| callbacks.conversation(n)),
        },
        "participants": { "from": from.wire() },
        "groupChat": meeting.chat(),
        "meetingInfo": meeting.info(),
        "endpointState": {
            "endpointStateSequenceNumber": 2,
            "endpointProperties": { "additionalEndpointProperties": { "infoShownInReportMode": "FullInformation" } },
        },
    })
}

/// Tells the others whether our microphone is off.
pub fn muted_body(from: &Participant, muted: bool, sequence: u32) -> Value {
    json!({
        "from": from.wire(),
        "endpointState": {
            "endpointStateSequenceNumber": sequence,
            "endpointProperties": { "additionalEndpointProperties": { "infoShownInReportMode": "FullInformation" } },
            "state": { "isMuted": muted },
        },
    })
}

/// What a 1:1 carries, from our side: our camera, and the screen of theirs
/// we see. (ScreenViewer is said only while there is one.)
pub fn direct_modalities(camera: bool, screen: bool) -> Vec<&'static str> {
    [("Audio", true), ("Video", camera), ("ScreenViewer", screen)].into_iter().filter(|(_, on)| *on).map(|(name, _)| name).collect()
}

/// A new offer of ours during a 1:1 call: our camera on or off, while we see
/// their screen or not.
pub fn renegotiation_body(from: &Participant, callbacks: &CallbackLinks, offer_sdp: &str, media_leg_id: &str, camera: bool, screen: bool) -> Value {
    json!({
        "mediaNegotiation": {
            "callModalities": direct_modalities(camera, screen),
            "sender": from.wire(),
            "links": { "mediaAnswer": callbacks.call("mediaAnswer"), "rejection": callbacks.call("rejection") },
            "mediaContent": {
                "contentType": SDP_CONTENT_TYPE,
                "blob": offer_sdp,
                "clientLocation": "BR",
                "mediaLegId": media_leg_id,
                "requiredFeatures": "nonByPass",
                "newOffer": false,
            },
        },
    })
}

/// Our answer to an offer Teams made during the call; `carries`, as Teams
/// names it.
pub fn media_answer_body(from: &Participant, callbacks: &CallbackLinks, answer_sdp: &str, media_leg_id: &str, carries: &[&str]) -> Value {
    json!({
        "mediaAnswer": {
            "callModalities": carries,
            "sender": from.wire(),
            "links": { "mediaAcknowledgement": callbacks.call("mediaAcknowledgement") },
            "clientContentForMediaController": {
                "controlVideoStreaming": callbacks.call("controlVideoStreaming"),
                "csrcInfo": callbacks.call("csrcInfo"),
            },
            "mediaContent": {
                "contentType": SDP_CONTENT_TYPE,
                "blob": answer_sdp,
                "clientLocation": "BR",
                "mediaLegId": media_leg_id,
            },
        },
    })
}

/// We could not answer Teams' offer.
pub fn media_failure_body(from: &Participant, call_id: &str) -> Value {
    json!({
        "mediaNegotiationFailure": { "sender": from.wire(), "code": 488, "subCode": 3102, "phrase": "CallEndReasonMediaAnswerError" },
        "debugContent": { "callId": call_id, "endpointId": from.endpoint_id },
    })
}

/// An offer Teams makes during a call (`call/mediaRenegotiation`).
pub struct Renegotiation {
    pub sdp: String,
    /// answered on a new peer connection, which takes the old one's place
    pub new_peer: bool,
    pub links: BTreeMap<String, String>,
}

impl Renegotiation {
    pub fn from_body(body: &Value) -> Option<Renegotiation> {
        let holder = if body.get("mediaContent").is_some() { body } else { body.as_object()?.values().find(|v| v.get("mediaContent").is_some())? };
        let media = &holder["mediaContent"];
        let yes = |k: &str| media[k].as_bool().unwrap_or(false);
        let mut links = string_links(&body["links"]);
        links.extend(string_links(&holder["links"]));
        Some(Renegotiation {
            sdp: media["blob"].as_str()?.to_string(),
            new_peer: yes("newOffer") || yes("escalationOccurring") || yes("isTwoPartyToMultiPartyEscalation"),
            links,
        })
    }
}

/// Letting one person in from the lobby (Teams web's admit, as
/// rusty-teams found it, MIT).
pub fn admit_body(from: &Participant, mri: &str, name: &str, callbacks: &CallbackLinks) -> Value {
    json!({
        "participants": { "from": from.wire(), "to": [{ "id": mri, "displayName": name }] },
        "links": {
            "admitFailure": callbacks.conversation("admitParticipantFailure"),
            "admitSuccess": callbacks.conversation("admitParticipantSuccess"),
        },
        "debugContent": { "causeId": crate::uuid() },
    })
}

/// Turns someone's microphone off (they may turn it on again).
pub fn mute_person_body(from: &Participant, mri: &str) -> Value {
    json!({ "from": from.wire(), "scope": "specified", "muteParticipants": [{ "id": mri }], "mediaTypes": ["audio"] })
}

/// Our hand up; the answer names the state ([`hand_id`]).
pub fn hand_up_body(from: &Participant, sequence: u32) -> Value {
    json!({ "from": from.wire(), "publishedState": { "stateType": "raiseHands", "level": "user", "content": { "skinTone": 2 }, "sequenceNumber": sequence } })
}

pub fn hand_id(answer: &Value) -> Option<String> {
    answer["publishStateResponse"]["stateId"].as_str().map(str::to_string)
}

pub fn hand_down_body(from: &Participant, sequence: u32, id: &str) -> Value {
    json!({ "from": from.wire(), "sequenceNumber": sequence, "scope": "specified", "stateIds": [id] })
}

/// The reactions a call has.
pub const REACTIONS: [&str; 5] = ["like", "heart", "applause", "laugh", "surprised"];

pub fn reaction_body(from: &Participant, name: &str) -> Value {
    let tone = matches!(name, "like" | "applause").then_some(2);
    json!({
        "from": from.wire(),
        "messageContent": [{
            "operationId": crate::uuid(),
            "type": "Reaction",
            "scope": "all",
            "to": [],
            "payload": { "values": [{ "id": crate::uuid(), "name": name, "count": 1, "attributes": { "skinTone": tone } }] },
        }],
    })
}

/// How sharp a picture we ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    /// one tile among many: up to 640x360, 30 a second
    Small,
    /// the one looked at, or one of a few: up to 720p, 30 a second
    Big,
    /// a shared screen: up to 1080p, 15 a second (as the web client asks)
    Screen,
}

/// Asks for someone's camera (`source`, from the roster) on one of our
/// video lines, or for none: the call leg's applyChannelParameters, as
/// rusty-teams found it (MIT). `light`: 7.5 a second, a computer with less
/// to decode.
pub fn video_request_body(mid: &str, stream_id: u32, source: Option<u32>, sequence: u64, detail: Detail, light: bool) -> Value {
    let (fs, fps) = match detail {
        Detail::Small => (920, 3000),
        Detail::Big => (3600, 3000),
        Detail::Screen => (8160, 1500),
    };
    let fps = if light { 750 } else { fps };
    // blocks a second; a screen's is over what its size makes, as the web client's
    let mbps = if detail == Detail::Screen { 9 * fps * 10 } else { fs * fps / 100 };
    let control = json!({
        "controlVideoStreaming": {
            "sequenceNumber": sequence,
            "controlInfo": {
                "sourceId": source.map_or(-1, i64::from),
                "streamMsid": stream_id,
                "fmtParams": [{ "max-fs": fs, "max-mbps": mbps, "max-fps": fps, "profile-level-id": "64001f" }],
            },
        },
    });
    json!({ "applyChannelParameters": { "multiChannelParameter": { "mids": [mid], "mediaParameter": control.to_string() } } })
}

/// What the mixer asks of a picture we send (the `controlVideoStreaming`
/// callback): the most it wants, and whether it waits for a whole picture.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PictureAsk {
    pub whole: bool,
    /// macroblocks (16x16) a picture
    pub max_fs: Option<u32>,
    pub max_fps: Option<f64>,
    /// macroblocks a second
    pub max_mbps: Option<u32>,
    /// bits a second
    pub max_bitrate: Option<u64>,
    /// which stream of ours (roster's `sourceId`)
    pub source: Option<u32>,
}

impl PictureAsk {
    /// How much a `w`x`h` picture shrinks to fit, and how many a second go.
    /// The mixer shows nobody a picture larger than it asked: they see the
    /// last one that fitted, frozen.
    pub fn fit(&self, w: u32, h: u32) -> (f64, Option<f64>) {
        let blocks = |by: f64| (f64::from(w) / by / 16.0).ceil() * (f64::from(h) / by / 16.0).ceil();
        let mut by = 1.0;
        if let Some(most) = self.max_fs.filter(|n| *n > 0) {
            while blocks(by) > f64::from(most) && by < 16.0 {
                by *= 1.01;
            }
        }
        let paced = self.max_mbps.filter(|n| *n > 0).map(|n| f64::from(n) / blocks(by).max(1.0));
        let fps = match (self.max_fps.filter(|n| *n > 0.0), paced) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        (by, fps.map(|n| n.max(1.0)))
    }
}

/// Its parameters come as an object or as "max-fs=920;KeyFrame=1", one set
/// or a list (rusty-teams' `send_control.rs`); with several, the most any asks.
pub fn picture_ask(body: &Value) -> PictureAsk {
    let mut ask = PictureAsk::default();
    let control = &body["controlVideoStreaming"]["controlInfo"];
    let infos: Vec<&Value> = control.as_array().map_or_else(|| vec![control], |a| a.iter().collect());
    for info in infos {
        ask.source = ask.source.or_else(|| info["sourceId"].as_u64().or_else(|| info["sourceId"].as_str()?.parse().ok()).and_then(|n| u32::try_from(n).ok()));
        let sets = [&info["fmtParamsList"], &info["fmtParams"]].into_iter().find(|v| !v.is_null()).unwrap_or(&Value::Null);
        for set in sets.as_array().map_or_else(|| vec![sets], |a| a.iter().collect()) {
            let number = |key: &str| match set {
                Value::String(s) => s.split(';').filter_map(|p| p.split_once('=')).find(|(k, _)| k.trim() == key).and_then(|(_, v)| v.trim().parse::<f64>().ok()),
                _ => set[key].as_f64().or_else(|| set[key].as_str()?.parse().ok()),
            };
            ask.whole |= number("KeyFrame").is_some_and(|n| n != 0.0);
            ask.max_fs = ask.max_fs.max(number("max-fs").map(|n| n as u32));
            ask.max_mbps = ask.max_mbps.max(number("max-mbps").map(|n| n as u32));
            ask.max_bitrate = ask.max_bitrate.max(number("max-br").map(|n| n as u64 * 1200));
            let fps = number("max-fps").map(|n| n / 100.0);
            ask.max_fps = if fps > ask.max_fps { fps } else { ask.max_fps };
        }
    }
    ask
}

/// Adds Teams' test bot to the conversation (after the mixer answered).
/// Our camera on: the mixer takes a line as sending only when told so
/// (its SDP alone leaves it receiving, and nobody sees the picture).
pub fn camera_body(mid: &str, on: bool, request_id: u32) -> Value {
    line_body(mid, on, "main-video", request_id)
}

/// The same for our shared screen's line.
pub fn screen_body(mid: &str, on: bool, request_id: u32) -> Value {
    line_body(mid, on, "applicationsharing-video", request_id)
}

fn line_body(mid: &str, on: bool, label: &str, request_id: u32) -> Value {
    let line = if on { json!({ "mid": mid, "direction": "sendrecv", "label": label }) } else { json!({ "mid": mid, "direction": "recvonly" }) };
    json!({ "UpdateMediaDescriptions": { "mediaDescriptions": { "descriptions": [line], "requestId": request_id } } })
}

/// What our camera can send: its picture's longer side, 15 a second, one
/// stream (no simulcast).
pub fn send_capabilities_body(mid: &str, width: u32, height: u32, sequence: u64) -> Value {
    let side = width.max(height);
    let caps = json!({ "maxVideoSendCapabilities": { "max-width": side, "max-height": side, "max-fps": 15, "max-streams": 1, "max-layers": 1, "sequence-number": sequence } });
    json!({ "applyChannelParameters": { "multiChannelParameter": { "mids": [mid], "mediaParameter": caps.to_string() } } })
}

pub fn echo_bot_body(from: &Participant, thread: Option<&str>, callbacks: &CallbackLinks) -> Value {
    json!({
        "disableUnmute": false,
        "participants": {
            "from": from.wire(),
            "to": [{ "id": ECHO_BOT_MRI, "participantId": crate::uuid() }],
        },
        "participantInvitationData": {},
        "replacementDetails": null,
        "groupContext": null,
        "groupChat": thread.map(|t| json!({ "threadId": t, "messageId": null })),
        "links": {
            "addParticipantSuccess": callbacks.conversation("addParticipantSuccess"),
            "addParticipantFailure": callbacks.conversation("addParticipantFailure"),
        },
    })
}

/// Hanging up: we leave the conversation.
pub fn leave_body(from: &Participant) -> Value {
    json!({
        "participants": { "from": from.wire() },
        "conversationTransactionEnd": { "reason": "noError", "code": 0, "phrase": "ConversationEndNoModalityConnected" },
        "callTransactionEnd": { "code": 0, "subCode": 0, "phrase": "CallEndReasonLocalUserInitiated", "resultCategories": ["Success"] },
    })
}

/// Giving up on a call nobody took yet: it stops ringing there.
pub fn cancel_body(from: &Participant) -> Value {
    json!({
        "participants": { "from": from.wire() },
        "conversationTransactionEnd": { "reason": "noError", "code": 0, "phrase": "ConversationEndNoModalityConnected" },
        "callTransactionEnd": { "code": 487, "subCode": 0, "phrase": "CallEndReasonLocalUserInitiated" },
    })
}

/// Someone calling us, as the push says it (`trouter::IncomingCall`'s
/// payload), and how to take the call (as rusty-teams found it, MIT).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub mri: String,
    pub name: String,
    pub video: bool,
    attach: String,
    controller: Option<String>,
    /// who we are in this call, when Teams says
    participant_id: Option<String>,
    offer: Option<String>,
}

impl Notification {
    pub fn from_payload(p: &Value) -> Option<Notification> {
        let n = &p["callNotification"];
        let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
        Some(Notification {
            mri: text(&n["from"]["id"])?,
            name: n["from"]["displayName"].as_str().unwrap_or_default().to_string(),
            video: n["callModalities"].as_array().is_some_and(|m| m.iter().any(|x| x == "Video")),
            attach: text(&n["links"]["attach"])?,
            controller: text(&p["conversationInvitation"]["conversationController"]),
            participant_id: text(&p["debugContent"]["participantId"]).or_else(|| text(&n["to"]["participantId"])),
            offer: text(&n["mediaContent"]["blob"]),
        })
    }

    pub fn participant_id(&self) -> String {
        self.participant_id.clone().unwrap_or_else(crate::uuid)
    }

    fn attach_body(&self, from: &Participant, callbacks: &CallbackLinks) -> Value {
        let mut body = json!({
            "attach": { "requireMediaContent": self.offer.is_none(), "links": { "end": callbacks.call("end") } },
            "capabilities": null,
            "endpointCapabilities": ENDPOINT_CAPABILITIES,
        });
        if let Some(controller) = &self.controller {
            body["additionalActions"] = json!([{
                "name": "join",
                "url": controller,
                "waitForResponse": true,
                "input": {
                    "conversationRequest": {
                        "roster": { "type": "Delta", "rosterUpdate": callbacks.conversation("rosterUpdate") },
                        "links": link_map(&SUBSCRIBE_LINKS, |n| callbacks.conversation(n)),
                    },
                    "participants": { "from": from.wire() },
                    "endpointMetadata": { "holographicCapabilities": 3 },
                    "endpointCapabilities": ENDPOINT_CAPABILITIES,
                },
            }]);
        }
        body
    }
}

/// A call that rings here: its offer, and its links (`acceptance`,
/// `progress`, `callLeg`).
pub struct Attached {
    pub offer: String,
    /// Teams' mixer talks to us; else the caller's own computer
    pub from_mixer: bool,
    pub links: BTreeMap<String, String>,
    pub conversation: Option<Conversation>,
}

fn attached_of(v: &Value, pushed: Option<&str>) -> Result<Attached> {
    let i = &v["callInvitation"];
    let media = &i["mediaContent"];
    Ok(Attached {
        offer: media["blob"].as_str().or(pushed).ok_or_else(|| anyhow!("call: it rang without an offer"))?.to_string(),
        from_mixer: media["fromMixer"].as_bool().unwrap_or(false),
        links: string_links(&i["links"]),
        conversation: conversation_of(&v["additionalActionResponses"][0]["output"]).ok(),
    })
}

/// It rings here: the caller hears it.
pub fn ringing_body(from: &Participant) -> Value {
    json!({ "callProgress": { "sender": from.wire(), "status": "ringing", "phrase": "ringing" } })
}

/// We take the call, with our answer to its offer.
pub fn accept_body(from: &Participant, callbacks: &CallbackLinks, answer_sdp: &str, media_leg_id: &str) -> Value {
    json!({
        "callAcceptance": {
            "acceptedBy": from.wire(),
            "acceptedCallModalities": modalities(false),
            "endpointCapabilities": ENDPOINT_CAPABILITIES,
            "clientEndpointCapabilities": CLIENT_ENDPOINT_CAPABILITIES,
            "links": acceptance_reply(callbacks)["callAcceptanceAcknowledgement"]["links"],
            "clientContentForMediaController": {
                "controlVideoStreaming": callbacks.call("controlVideoStreaming"),
                "csrcInfo": callbacks.call("csrcInfo"),
            },
            "mediaContent": { "contentType": SDP_CONTENT_TYPE, "blob": answer_sdp, "clientLocation": "BR", "mediaLegId": media_leg_id },
            "pstnContent": { "emergencyCallCountry": "", "platformName": PLATFORM_NAME, "publicApiCall": false },
            "callKeepAliveInterval": null,
        },
    })
}

/// The links Teams answers when we take a call.
pub fn acknowledged_links(v: &Value) -> BTreeMap<String, String> {
    string_links(&v["callAcceptanceAcknowledgement"]["links"])
}

/// Ends our leg of a call: declined (it was ringing), or hung up.
pub fn leg_end_body(declined: bool) -> Value {
    json!({ "callEnd": { "code": if declined { 603 } else { 0 }, "subCode": 0, "phrase": "CallEndReasonLocalUserInitiated", "resultCategories": ["Success"] } })
}

/// Why a call ended, in words, from a `call/end` or a failed invitation.
pub fn end_words(body: &Value) -> String {
    let end = [&body["callEnd"], &body["callTransactionEnd"]].into_iter().find(|e| e.is_object());
    let (code, sub) = end.map_or((None, 0), |e| (e["code"].as_i64(), e["subCode"].as_i64().unwrap_or(0)));
    match (code, sub) {
        (Some(603), _) | (_, 10603) => "declined",
        (Some(408), _) | (_, 10408 | 10486) => "no answer",
        (Some(480), _) => "not available",
        (Some(487), _) => "cancelled",
        (Some(450), _) => "answered elsewhere",
        (Some(451 | 452), _) => "forwarded",
        (Some(0), _) => "they hung up",
        _ => end.and_then(|e| e["phrase"].as_str()).or_else(|| body.pointer("/conversationEnd/reason")?.as_str()).unwrap_or("ended by Teams"),
    }
    .to_string()
}

/// Our answer to the service's acceptance callback: where to send what
/// comes later in the call.
pub fn acceptance_reply(callbacks: &CallbackLinks) -> Value {
    let names = ["mediaRenegotiation", "transfer", "replacement", "balanceUpdate", "retargetCompletion", "controlVideoStreaming", "updateMediaDescriptions"];
    json!({ "callAcceptanceAcknowledgement": { "links": link_map(&names, |n| callbacks.call(n)) } })
}

/// A call's own host (`*.skype.com`) goes through the flight proxy; Teams'
/// hosts as they are; anything else is refused (the token goes along).
pub fn routed(url: &str) -> Result<String> {
    let rest = url.strip_prefix("https://").ok_or_else(|| anyhow!("not https: {url}"))?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.split(':').next().unwrap_or(host);
    if host.ends_with(".skype.com") {
        return Ok(format!("{FLIGHTPROXY_EP}/{host}{path}"));
    }
    if host == "teams.microsoft.com" || host.ends_with(".teams.microsoft.com") {
        return Ok(url.to_string());
    }
    bail!("not a Teams host: {host}")
}

/// Sends call requests with the ic3 token.
#[derive(Clone)]
pub struct Signaling {
    pub http: Client,
    pub token: String,
    chain_id: String,
    log: Log,
    /// a made-up service in the tests: what is posted goes there
    #[cfg(test)]
    pub made_up: Option<tokio::sync::mpsc::UnboundedSender<(String, Value)>>,
}

impl Signaling {
    pub fn new(http: Client, ic3_token: String, log: Log) -> Self {
        Signaling { http, token: ic3_token, chain_id: crate::uuid(), log, #[cfg(test)] made_up: None }
    }

    fn request(&self, method: reqwest::Method, url: &str) -> Result<reqwest::RequestBuilder> {
        Ok(self
            .http
            .request(method, routed(url)?)
            .bearer_auth(&self.token)
            .header("X-Microsoft-Skype-Chain-ID", &self.chain_id)
            .header("X-Microsoft-Skype-Message-ID", crate::uuid())
            .header("X-Microsoft-Skype-Client", CLIENT_HEADER)
            .header("MS-Teams-Region", "de")
            .header("MS-Teams-Partition", "de01")
            .header("MS-Teams-Ring", "general")
            .header("X-MS-Migration", "True"))
    }

    /// Waits on the conversation's long poll (Teams web keeps one open
    /// during a call); the link to wait on next.
    pub async fn poll(&self, url: &str) -> Result<Option<String>> {
        let resp = self.request(reqwest::Method::GET, url)?.header("X-UseBatching", "1").send().await?.error_for_status()?;
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        Ok(v["nextSubscribeUrl"].as_str().map(str::to_string))
    }

    pub async fn post(&self, what: &str, url: &str, body: Option<&Value>) -> Result<Value> {
        #[cfg(test)]
        if let Some(to) = &self.made_up {
            let _ = to.send((url.to_string(), body.cloned().unwrap_or(Value::Null)));
            return Ok(Value::Null);
        }
        let started = std::time::Instant::now();
        let mut req = self.request(reqwest::Method::POST, url)?;
        req = match body {
            Some(b) => req.json(b),
            None => req.header("Content-Length", "0"),
        };
        let resp = req.send().await.with_context(|| format!("call: {what}"))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        self.log.body(&format!("-> {what}: HTTP {} in {} ms", status.as_u16(), started.elapsed().as_millis()), &serde_json::from_str(&text).unwrap_or(Value::Null));
        if !status.is_success() {
            let short: String = text.chars().take(300).collect();
            bail!("call: {what}: HTTP {status}: {short}");
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// Takes hold of a call that rings: its offer and links.
    pub async fn attach(&self, n: &Notification, from: &Participant, callbacks: &CallbackLinks) -> Result<Attached> {
        attached_of(&self.post("taking hold of the call", &n.attach, Some(&n.attach_body(from, callbacks))).await?, n.offer.as_deref())
    }

    /// Ends our leg of a call ([`leg_end_body`]).
    pub async fn end_leg(&self, url: &str, declined: bool) -> Result<()> {
        let resp = self.request(reqwest::Method::DELETE, url)?.json(&leg_end_body(declined)).send().await.context("call: ending it")?;
        self.log.line(&format!("-> ending our leg: HTTP {}", resp.status().as_u16()));
        Ok(())
    }

    /// Starts the conversation; the answer has its controller and links.
    pub async fn create(&self, body: &Value) -> Result<Conversation> {
        conversation_of(&self.post("starting the call", EPCONV_URL, Some(body)).await?)
    }

    /// Joins the call of a meeting we subscribed to. One already running
    /// answers from the conversation that owns it: its links win.
    pub async fn join(&self, subscribed: Conversation, body: &Value) -> Result<Conversation> {
        let v = self.post("joining the meeting", &subscribed.controller, Some(body)).await?;
        let Ok(joined) = conversation_of(&v) else { return Ok(subscribed) };
        let mut links = subscribed.links;
        links.extend(joined.links);
        Ok(Conversation { controller: joined.controller, links, roster: joined.roster })
    }
}

/// Credentials for Teams' media relays (TURN), for one call.
#[derive(Debug, Clone)]
pub struct Relay {
    pub username: String,
    pub password: String,
}

/// The relay hosts' world gateway: DNS picks the nearest pool.
pub const RELAY_HOST: &str = "gateway-world.az.relay.teams.cloud.microsoft";

impl Relay {
    pub async fn fetch(http: &Client, ic3_token: &str) -> Result<Relay> {
        let v: Value = http
            .get("https://teams.microsoft.com/trap/tokens")
            .bearer_auth(ic3_token)
            .header("api-version", "2")
            .header("X-MS-Migration", "True")
            .header("Accept", "application/json, text/javascript")
            .send()
            .await?
            .error_for_status()
            .context("call: relay credentials")?
            .json()
            .await?;
        let t = &v["tokens"][0];
        Ok(Relay {
            username: t["username"].as_str().ok_or_else(|| anyhow!("call: no relay credentials"))?.to_string(),
            password: t["password"].as_str().unwrap_or_default().to_string(),
        })
    }

    pub fn urls(&self) -> Vec<String> {
        vec![
            format!("turn:{RELAY_HOST}:3478?transport=udp"),
            format!("turn:{RELAY_HOST}:443?transport=tcp"),
            format!("turns:{RELAY_HOST}:443"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> Participant {
        Participant { mri: "8:orgid:me".into(), display_name: "Ana".into(), endpoint_id: "ep".into(), participant_id: "p".into() }
    }

    #[test]
    fn what_the_mixer_asks_of_our_picture() {
        let ask = |info: Value| picture_ask(&json!({ "controlVideoStreaming": { "controlInfo": info, "sequenceNumber": 1 } }));
        let whole = PictureAsk { whole: true, max_fs: Some(920), max_fps: Some(30.0), ..Default::default() };
        assert_eq!(ask(json!([{ "control": "start", "sourceId": 1, "fmtParams": "max-fs=920;max-fps=3000;max-br=1500;KeyFrame=1" }])), PictureAsk { source: Some(1), max_bitrate: Some(1_800_000), ..whole.clone() });
        assert_eq!(ask(json!([{ "fmtParams": null, "fmtParamsList": [{ "max-fs": "920", "max-fps": 3000, "KeyFrame": "1" }] }])), whole);
        assert!(!ask(json!([{ "fmtParamsList": ["max-fs=920;KeyFrame=0"] }])).whole);
        assert_eq!(ask(Value::Null), PictureAsk::default());
        // a webcam's 640x480 is 1200 blocks: over what it usually takes
        for (most, size) in [(240, (640, 360)), (405, (640, 360)), (920, (640, 480)), (240, (1280, 720))] {
            let (by, _) = PictureAsk { max_fs: Some(most), ..Default::default() }.fit(size.0, size.1);
            let (w, h) = (f64::from(size.0) / by, f64::from(size.1) / by);
            let blocks = (w / 16.0).ceil() * (h / 16.0).ceil();
            assert!(by > 1.0 && blocks <= f64::from(most) && blocks > f64::from(most) * 0.85, "{most}: {w}x{h}");
        }
        assert_eq!(whole.fit(640, 360), (1.0, Some(30.0)));
        assert_eq!(PictureAsk { max_mbps: Some(13_800), ..whole.clone() }.fit(640, 360).1, Some(15.0));
    }

    #[test]
    fn a_test_call_starts_with_nobody_dialled() {
        let cb = CallbackLinks::new("https://trouter.example/v4/f/abc/", "call1");
        let b = epconv_body(&me(), &cb, &Target::Echo, "v=0", "leg", false);
        assert_eq!(b["conversationRequest"]["scenario"], "UserInitiatedTestCall");
        assert_eq!(b["conversationRequest"]["suppressDialout"], true);
        assert_eq!(b["participants"]["to"].as_array().unwrap().len(), 0);
        let accept = b["callInvitation"]["links"]["acceptance"].as_str().unwrap();
        assert!(accept.starts_with("https://trouter.example/v4/f/abc/callAgent/call1/") && accept.ends_with("/call/acceptance/"));
        assert_eq!(b["callInvitation"]["mediaContent"]["blob"], "v=0");
        assert_eq!(echo_bot_body(&me(), Some("19:a_b@unq.gbl.spaces"), &cb)["participants"]["to"][0]["id"], ECHO_BOT_MRI);
    }

    #[test]
    fn a_call_to_someone_rings_them() {
        let callbacks = CallbackLinks::new("https://push.example/v4/f/x/", "c1");
        let from = Participant { mri: "8:orgid:me".into(), display_name: "Me".into(), endpoint_id: "e".into(), participant_id: "p".into() };
        let ana = ("8:orgid:ana".to_string(), "Ana".to_string());
        let b = epconv_body(&from, &callbacks, &Target::Person(&ana), "v=0", "leg", false);
        assert_eq!(b["participants"]["to"], json!([{ "id": "8:orgid:ana", "displayName": "Ana" }]));
        assert_eq!(b["conversationRequest"]["suppressDialout"], false);
        assert_eq!(b["groupChat"], Value::Null);
        assert_eq!(b["callInvitation"]["mediaContent"]["requiredFeatures"], "nonByPass");
        assert!(b["callInvitation"]["mediaContent"].get("mediaDescriptions").is_none());
        assert_eq!(cancel_body(&from)["callTransactionEnd"]["code"], 487);
    }

    #[test]
    fn a_ring_is_read_and_taken() {
        let payload = json!({
            "callNotification": { "from": { "id": "8:orgid:ana", "displayName": "Ana" }, "links": { "attach": "https://x.teams.microsoft.com/attach" }, "callModalities": ["Audio", "Video"] },
            "conversationInvitation": { "conversationController": "https://x.teams.microsoft.com/conv" },
            "debugContent": { "participantId": "p-1" },
        });
        let n = Notification::from_payload(&payload).unwrap();
        assert_eq!((n.mri.as_str(), n.name.as_str(), n.video, n.participant_id().as_str()), ("8:orgid:ana", "Ana", true, "p-1"));
        let callbacks = CallbackLinks::new("https://push.example/v4/f/x/", "c1");
        let from = Participant { mri: "8:orgid:me".into(), display_name: "Me".into(), endpoint_id: "e".into(), participant_id: n.participant_id() };
        let b = n.attach_body(&from, &callbacks);
        assert_eq!(b["attach"]["requireMediaContent"], true);
        assert_eq!(b["additionalActions"][0]["url"], "https://x.teams.microsoft.com/conv");
        // attached: the offer, the caller's own computer, no conversation said
        let a = attached_of(&json!({ "callInvitation": { "mediaContent": { "blob": "v=0" }, "links": { "acceptance": "https://x/a", "callLeg": "https://x/l" } } }), None).unwrap();
        assert_eq!((a.offer.as_str(), a.from_mixer, a.conversation.is_none()), ("v=0", false, true));
        assert_eq!(a.links["callLeg"], "https://x/l");
        assert!(attached_of(&json!({}), None).is_err());
        // without a way to take it, it is not a ring for us
        assert_eq!(Notification::from_payload(&json!({ "callNotification": { "from": { "id": "8:orgid:ana" } } })), None);
        let accepted = accept_body(&from, &callbacks, "v=0", "leg");
        assert_eq!(accepted["callAcceptance"]["acceptedCallModalities"], json!(["Audio"]));
        assert!(accepted["callAcceptance"]["links"]["mediaRenegotiation"].is_string());
    }

    #[test]
    fn why_a_call_ended() {
        assert_eq!(end_words(&json!({ "callEnd": { "code": 603, "subCode": 0 } })), "declined");
        assert_eq!(end_words(&json!({ "callEnd": { "code": 0, "subCode": 0, "phrase": "x" } })), "they hung up");
        assert_eq!(end_words(&json!({ "callEnd": { "code": 500, "subCode": 10408 } })), "no answer");
        assert_eq!(end_words(&json!({ "callEnd": { "code": 500, "phrase": "Oops" } })), "Oops");
        assert_eq!(end_words(&json!({ "conversationEnd": { "reason": "noError" } })), "noError");
        assert_eq!(end_words(&json!({})), "ended by Teams");
    }

    #[test]
    fn a_meeting_joins_by_its_link() {
        let url = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_x%40thread.v2/0?context=%7b%22Tid%22%3a%22t1%22%2c%22Oid%22%3a%22o1%22%7d";
        let m = Meeting::from_join_url(url).unwrap();
        assert_eq!(m, Meeting { thread: "19:meeting_x@thread.v2".into(), tenant: "t1".into(), organizer: "o1".into() });
        assert_eq!(Meeting::from_join_url("https://teams.microsoft.com/l/meetup-join/19%3ax%40thread.v2/0"), None);
        let cb = CallbackLinks::new("https://trouter.example/v4/f/abc/", "call1");
        let b = epconv_body(&me(), &cb, &Target::Meeting(&m), "v=0", "leg", false);
        assert_eq!(b["groupChat"], json!({ "threadId": "19:meeting_x@thread.v2", "messageId": "0" }));
        assert_eq!(b["meetingInfo"], json!({ "tenantId": "t1", "organizerId": "o1" }));
        assert!(b["participants"]["to"].as_array().unwrap().is_empty() && b["conversationRequest"].get("scenario").is_none());
        let s = subscribe_body(&me(), &cb, &m);
        assert!(s.get("callInvitation").is_none());
        assert_eq!(s["conversationRequest"]["links"].as_object().unwrap().len(), 6);
    }

    #[test]
    fn an_offer_during_the_call() {
        let r = Renegotiation::from_body(&json!({ "mediaNegotiation": {
            "links": { "mediaAnswer": "https://cc.skype.com/a", "rejection": "https://cc.skype.com/r" },
            "mediaContent": { "blob": "v=0", "newOffer": true },
        } }))
        .unwrap();
        assert_eq!((r.sdp.as_str(), r.new_peer, r.links["mediaAnswer"].as_str()), ("v=0", true, "https://cc.skype.com/a"));
        assert!(Renegotiation::from_body(&json!({ "x": {} })).is_none());
    }

    #[test]
    fn a_light_call_asks_for_fewer_pictures() {
        let ask = |detail, light| {
            let body = video_request_body("3", 7, Some(9), 1, detail, light);
            let control: Value = serde_json::from_str(body["applyChannelParameters"]["multiChannelParameter"]["mediaParameter"].as_str().unwrap()).unwrap();
            let p = control["controlVideoStreaming"]["controlInfo"]["fmtParams"][0].clone();
            (p["max-fs"].as_u64().unwrap(), p["max-mbps"].as_u64().unwrap(), p["max-fps"].as_u64().unwrap())
        };
        assert_eq!(ask(Detail::Small, false), (920, 27_600, 3000));
        assert_eq!(ask(Detail::Big, false), (3600, 108_000, 3000));
        assert_eq!(ask(Detail::Screen, false), (8160, 135_000, 1500));
        assert_eq!(ask(Detail::Small, true), (920, 6_900, 750));
        assert_eq!(ask(Detail::Screen, true), (8160, 67_500, 750));
    }

    #[test]
    fn calls_hosts_go_through_the_proxy() {
        assert_eq!(routed("https://cc.skype.com/conv/x").unwrap(), "https://api.flightproxy.teams.microsoft.com/api/v2/ep/cc.skype.com/conv/x");
        assert_eq!(routed("https://api-emea.flightproxy.teams.microsoft.com/a").unwrap(), "https://api-emea.flightproxy.teams.microsoft.com/a");
        assert!(routed("https://evil.example/x").is_err());
        assert!(routed("http://cc.skype.com/x").is_err());
    }
}
