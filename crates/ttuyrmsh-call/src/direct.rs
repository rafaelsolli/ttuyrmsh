//! The camera of a 1:1 call. No mixer stands in between: turning a camera
//! on or off is a new offer on the same connection, which the other
//! computer answers (as rusty-teams found it, MIT: `call/peer_sdp.rs`,
//! `call/followed_streams.rs`, `hold.rs`).

use anyhow::{anyhow, bail, Result};
use libwebrtc::media_stream_track::MediaStreamTrack;
use libwebrtc::peer_connection::{AnswerOptions, OfferOptions, PeerConnection, SignalingState};
use libwebrtc::rtp_transceiver::{RtpTransceiver, RtpTransceiverDirection};
use libwebrtc::session_description::{SdpType, SessionDescription};
use libwebrtc::stats::RtcStats;

use super::{Media, Offer};
use crate::candidates::{negotiated_setup, SdpKind};
use crate::sdp::{self, LineRole, OfferPlan, RemoteOffer};

fn sends(direction: Option<&str>) -> bool {
    matches!(direction, Some("sendrecv" | "sendonly"))
}

fn receives(direction: Option<&str>) -> bool {
    matches!(direction, Some("sendrecv" | "recvonly"))
}

pub(super) fn direction_of(sdp: &str, mid: &str) -> Option<String> {
    let sdp = sdp::parse(sdp).ok()?;
    sdp.media.iter().find(|m| m.mid() == Some(mid) && m.port != "0")?.direction().map(str::to_string)
}

/// `sdp` with each video line's direction as `pick` says (by its mid; none:
/// as it is). Only that text changes: libwebrtc made the rest.
pub(super) fn with_directions(sdp: &str, pick: impl Fn(&str) -> Option<&'static str>) -> String {
    const DIRECTIONS: [&str; 4] = ["a=sendrecv", "a=sendonly", "a=recvonly", "a=inactive"];
    let mut out: Vec<String> = sdp.lines().map(str::to_string).collect();
    let starts: Vec<usize> = (0..out.len()).filter(|i| out[*i].starts_with("m=")).chain([out.len()]).collect();
    for w in starts.windows(2) {
        if !out[w[0]].starts_with("m=video") {
            continue;
        }
        let Some(new) = out[w[0]..w[1]].iter().find_map(|l| l.strip_prefix("a=mid:")).and_then(&pick) else { continue };
        if let Some(line) = out[w[0]..w[1]].iter_mut().find(|l| DIRECTIONS.contains(&l.as_str())) {
            *line = format!("a={new}");
        }
    }
    out.join("\r\n") + "\r\n"
}

/// The line their camera (and so ours) goes on, in an offer of theirs.
fn camera_mid(remote: &RemoteOffer) -> Option<String> {
    let main: Vec<&String> = remote.lines.iter().filter(|l| l.role == LineRole::MainVideo).filter_map(|l| l.browser_mids.first()).collect();
    main.iter().find(|m| receives(direction_of(&remote.browser_sdp, m).as_deref())).or(main.first()).map(|m| m.to_string())
}

fn stopped(line: &RtpTransceiver) -> bool {
    line.direction() == RtpTransceiverDirection::Stopped || line.current_direction() == Some(RtpTransceiverDirection::Stopped)
}

fn text(sdp: Option<SessionDescription>) -> Option<String> {
    sdp.map(|s| s.to_string())
}

impl Media {
    /// The other side is someone's computer (a 1:1 call), not Teams' mixer.
    pub fn direct(&self) -> bool {
        self.direct
    }

    /// Teams' mixer answered a 1:1 call of ours after all.
    pub fn through_the_mixer(&mut self) {
        self.direct = false;
    }

    /// We want them to see something: our camera, or a clip in its place.
    pub fn picture_wanted(&self) -> bool {
        self.camera.is_some() || self.shown.is_some()
    }

    /// Both sides agreed that our picture goes out.
    pub fn picture_agreed(&self) -> bool {
        let Some(mid) = self.camera_line.as_ref().and_then(|l| l.mid()) else { return false };
        let of = |sdp: Option<SessionDescription>| text(sdp).and_then(|s| direction_of(&s, &mid));
        sends(of(self.peer.current_local_description()).as_deref()) && receives(of(self.peer.current_remote_description()).as_deref())
    }

    /// The line their camera comes on, while it is on.
    pub fn their_camera(&self) -> Option<String> {
        if !self.direct || self.video.is_none() {
            return None;
        }
        let mid = self.camera_line.as_ref()?.mid()?;
        let theirs = text(self.peer.current_remote_description())?;
        let ours = text(self.peer.current_local_description())?;
        (sends(direction_of(&theirs, &mid).as_deref()) && receives(direction_of(&ours, &mid).as_deref())).then_some(mid)
    }

    /// An offer of ours waits for its answer.
    pub fn offering(&self) -> bool {
        self.again.is_some()
    }

    /// A new offer during the call: our picture on or off, as it is now.
    pub async fn offer_again(&mut self) -> Result<String> {
        if !self.direct || self.video.is_none() {
            bail!("this call takes no picture of ours");
        }
        if self.offering() || self.peer.signaling_state() != SignalingState::Stable {
            bail!("another change is under way");
        }
        let on = self.picture_wanted();
        if self.camera_line.as_ref().is_none_or(stopped) {
            // they refused that line before, or offered none
            self.camera_line = Some(self.add_camera_line()?);
            self.put_picture()?;
        }
        let line = self.camera_line.clone().ok_or_else(|| anyhow!("no line for the camera"))?;
        if on {
            line.set_direction(RtpTransceiverDirection::SendRecv).map_err(|e| anyhow!("{e}"))?;
            let _ = self.fit_camera();
        }
        let known: Vec<String> = self.peer.transceivers().iter().filter_map(|t| t.mid()).collect();
        let camera = line.mid();
        let theirs = camera.as_ref().and_then(|m| direction_of(&text(self.peer.current_remote_description())?, m));
        let offer = self
            .peer
            .create_offer(OfferOptions { offer_to_receive_audio: true, offer_to_receive_video: true, ..OfferOptions::default() })
            .await
            .map_err(|e| anyhow!("our new offer: {e}"))?;
        let browser = with_directions(&sdp::with_teams_red_payload(&offer.to_string()), |mid| {
            // a line just made has no number yet: the one we don't know
            let ours = camera.as_deref().map_or_else(|| !known.iter().any(|k| k == mid), |c| c == mid);
            Some(match (ours, on, sends(theirs.as_deref())) {
                (true, true, _) => "sendrecv",
                (true, false, true) => "recvonly",
                _ => "inactive",
            })
        });
        let desc = SessionDescription::parse(&browser, SdpType::Offer).map_err(|e| anyhow!("our new offer: {e:?}"))?;
        self.peer.set_local_description(desc).await.map_err(|e| anyhow!("our new offer: {e}"))?;
        let made = async {
            let mut numbers = rand::random::<u32>;
            let plan = OfferPlan { screen_share_mids: self.share_mids.clone(), ..OfferPlan::default() };
            let mut signaled = sdp::to_teams_offer(&browser, &plan, &mut numbers).map_err(|e| anyhow!("{e}"))?;
            signaled.sdp = self.reachable(&signaled.sdp, SdpKind::Offer).await?;
            // who leads the encryption stays as it was agreed
            if let Some(role) = negotiated_setup(text(self.peer.current_local_description()).as_deref(), text(self.peer.current_remote_description()).as_deref()) {
                signaled.sdp = signaled.sdp.replace("a=setup:actpass", &format!("a=setup:{role}"));
            }
            Ok::<_, anyhow::Error>(signaled)
        }
        .await;
        match made {
            Ok(signaled) => {
                let sdp = signaled.sdp.clone();
                self.again = Some(Offer { signaled, browser });
                Ok(sdp)
            }
            Err(e) => {
                undo(&self.peer).await;
                Err(e)
            }
        }
    }

    /// Their answer to it.
    pub async fn answered_again(&mut self, teams_sdp: &str) -> Result<()> {
        let Some(offer) = self.again.take() else { bail!("an answer to no offer of ours") };
        let done = async {
            let answer = sdp::to_browser_answer(teams_sdp, &offer.signaled, &offer.browser).map_err(|e| anyhow!("{e}"))?;
            let desc = SessionDescription::parse(&answer, SdpType::Answer).map_err(|e| anyhow!("{e:?}"))?;
            self.peer.set_remote_description(desc).await.map_err(|e| anyhow!("{e}"))
        }
        .await;
        if done.is_err() {
            undo(&self.peer).await;
        }
        let _ = self.fit_camera();
        done
    }

    /// Our offer is given up: as it was before it.
    pub async fn take_back(&mut self) {
        if self.again.take().is_some() {
            undo(&self.peer).await;
        }
    }

    /// The picture that should go out, on our camera's line.
    fn put_picture(&self) -> Result<()> {
        let Some(line) = &self.camera_line else { return Ok(()) };
        let track = self.shown.as_ref().map(|(t, ..)| t).or(self.camera.as_ref().map(|(t, _)| t));
        line.sender().set_track(track.map(|t| MediaStreamTrack::Video(t.clone()))).map_err(|e| anyhow!("the camera: {e}"))
    }

    /// Their offer is set: our camera's line in it, sending when it is on.
    /// The others (a shared screen) are refused.
    pub(super) fn meet_camera(&mut self, remote: &RemoteOffer) -> Result<Option<String>> {
        let mid = camera_mid(remote);
        self.share_mids = remote.plan().screen_share_mids;
        let mut found = None;
        for t in self.peer.transceivers() {
            if !matches!(t.receiver().track(), Some(MediaStreamTrack::Video(_))) {
                continue;
            }
            if mid.is_some() && t.mid() == mid {
                found = Some(t);
            } else {
                let _ = t.stop();
            }
        }
        self.camera_line = found;
        let Some(line) = &self.camera_line else { return Ok(None) };
        if self.picture_wanted() {
            line.set_direction(RtpTransceiverDirection::SendRecv).map_err(|e| anyhow!("the camera: {e}"))?;
        }
        self.put_picture()?;
        Ok(mid)
    }

    /// Their camera is on and its pictures don't come out here: put right on
    /// our side alone, with nothing said to them. What was done, if any.
    ///
    /// Teams on a computer names one stream for its camera and may send
    /// another of the same range; libwebrtc shows only the one named. And
    /// packets that come before the description is in place can leave the
    /// stream with no outlet (libwebrtc's "not connected to a VideoSink"):
    /// it is read, and shown nowhere.
    pub async fn follow_camera(&self) -> Result<Option<&'static str>> {
        let Some(received) = self.video.as_ref() else { return Ok(None) };
        let mid = self.their_camera().filter(|_| !self.offering() && self.peer.signaling_state() == SignalingState::Stable);
        let Some(mid) = mid else {
            *received.looked.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return Ok(None);
        };
        let inbound: Vec<Inbound> = self
            .peer
            .get_stats()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|s| match s {
                RtcStats::InboundRtp(i) if i.stream.kind == "video" => {
                    Some(Inbound { mid: i.inbound.mid, ssrc: i.stream.ssrc, last_ms: i.inbound.last_packet_received_timestamp, pictures: i.inbound.frames_decoded })
                }
                _ => None,
            })
            .collect();
        let (Some(remote), Some(local)) = (text(self.peer.current_remote_description()), text(self.peer.current_local_description())) else { return Ok(None) };
        let moves = moved(&remote, &inbound);
        if !moves.is_empty() {
            self.describe_alone(&renamed(&remote, &local, &moves)?, &local).await?;
            return Ok(Some("their camera comes on another stream; followed"));
        }
        let now = inbound.iter().filter(|s| s.mid == mid).max_by(|a, b| a.last_ms.total_cmp(&b.last_ms)).map(|s| (s.ssrc, s.pictures, received.on(&mid)));
        let before = std::mem::replace(&mut *received.looked.lock().unwrap_or_else(|e| e.into_inner()), now);
        if !stuck(before, now) {
            return Ok(None);
        }
        self.take_any_stream(&mid, &remote, &local).await?;
        Ok(Some("their camera had no outlet here; now any stream on its line has"))
    }

    /// Their camera's line no longer names its stream: what comes on it goes
    /// to our outlet, whatever its number. (To stop the line and start it
    /// would not do: what comes meanwhile takes the outlet away again.)
    async fn take_any_stream(&self, mid: &str, remote: &str, local: &str) -> Result<()> {
        self.describe_alone(&unnamed(&renamed(remote, local, &[])?, mid)?, local).await
    }

    /// Their description changes on our side alone. What does not send in
    /// `local` still does not.
    async fn describe_alone(&self, remote: &str, local: &str) -> Result<()> {
        let desc = SessionDescription::parse(remote, SdpType::Offer).map_err(|e| anyhow!("{e:?}"))?;
        self.peer.set_remote_description(desc).await.map_err(|e| anyhow!("{e}"))?;
        let answered = async {
            let answer = self.peer.create_answer(AnswerOptions::default()).await.map_err(|e| anyhow!("{e}"))?.to_string();
            let answer = with_directions(&answer, |mid| match direction_of(local, mid).as_deref() {
                Some("recvonly") => Some("recvonly"),
                Some("inactive") => Some("inactive"),
                _ => None,
            });
            let desc = SessionDescription::parse(&answer, SdpType::Answer).map_err(|e| anyhow!("{e:?}"))?;
            self.peer.set_local_description(desc).await.map_err(|e| anyhow!("{e}"))
        }
        .await;
        if answered.is_err() {
            if let Ok(back) = SessionDescription::parse("", SdpType::Rollback) {
                let _ = self.peer.set_remote_description(back).await;
            }
        }
        answered
    }
}

#[cfg(test)]
impl Media {
    /// As when their camera had no outlet.
    pub async fn put_right(&self) {
        let (remote, local) = (text(self.peer.current_remote_description()).unwrap(), text(self.peer.current_local_description()).unwrap());
        self.take_any_stream(&self.their_camera().unwrap(), &remote, &local).await.unwrap();
    }
}

/// Pictures were read and none came out, from one look to the next: (their
/// stream, the pictures it had, those that came out).
fn stuck(before: Option<(u32, u32, u64)>, now: Option<(u32, u32, u64)>) -> bool {
    /// fewer may still be on their way out
    const ENOUGH: u32 = 5;
    matches!((before, now), (Some((s, read, out)), Some((s2, read2, out2))) if s == s2 && out == out2 && read2 >= read.saturating_add(ENOUGH))
}

async fn undo(peer: &PeerConnection) {
    if let Ok(back) = SessionDescription::parse("", SdpType::Rollback) {
        let _ = peer.set_local_description(back).await;
    }
}

/// A stream of pictures that comes in.
struct Inbound {
    mid: String,
    ssrc: u32,
    last_ms: f64,
    pictures: u32,
}

/// The stream a line names, and the one of its repeated packets.
fn named(line: &sdp::Media) -> Option<(u32, Option<u32>)> {
    let mut groups = line.values("ssrc-group");
    if let Some(group) = groups.next() {
        let mut ids = group.strip_prefix("FID ")?.split(' ').map(str::parse);
        let pair = (ids.next()?.ok()?, Some(ids.next()?.ok()?));
        return groups.next().is_none().then_some(pair);
    }
    Some((line.value("ssrc")?.split(' ').next()?.parse().ok()?, None))
}

/// Lines whose named stream is silent while another one comes: (mid, the
/// one named, the one that comes).
fn moved(remote: &str, inbound: &[Inbound]) -> Vec<(String, u32, u32)> {
    /// how much newer the other one's last packet is, and how many pictures
    /// it gave first: right after a new offer the one before still arrives
    const SILENCE_MS: f64 = 500.0;
    const SETTLED: u32 = 10;
    let Ok(remote) = sdp::parse(remote) else { return Vec::new() };
    let taken: Vec<u32> = remote.media.iter().flat_map(|l| l.values("ssrc")).filter_map(|v| v.split(' ').next()?.parse().ok()).collect();
    let mut moves = Vec::new();
    for line in remote.media.iter().filter(|l| l.kind == "video") {
        let (Some(mid), Some((name, _))) = (line.mid(), named(line)) else { continue };
        let streams = || inbound.iter().filter(|s| s.mid == mid);
        let Some(newest) = streams().max_by(|a, b| a.last_ms.total_cmp(&b.last_ms)) else { continue };
        let named_ms = streams().find(|s| s.ssrc == name).map_or(0.0, |s| s.last_ms);
        if !taken.contains(&newest.ssrc) && newest.pictures >= SETTLED && newest.last_ms > named_ms + SILENCE_MS {
            moves.push((mid.to_string(), name, newest.ssrc));
        }
    }
    moves
}

/// `remote` naming the streams that come. The lines we refused (`local`)
/// stay refused: offered again they would come back on our side only.
fn renamed(remote: &str, local: &str, moves: &[(String, u32, u32)]) -> Result<String> {
    let mut remote = sdp::parse(remote).map_err(|e| anyhow!("{e}"))?;
    let local = sdp::parse(local).map_err(|e| anyhow!("{e}"))?;
    let refused: Vec<&str> = local.media.iter().filter(|l| l.port == "0").filter_map(|l| l.mid()).collect();
    for line in &mut remote.media {
        let mid = line.mid().unwrap_or_default().to_string();
        if refused.contains(&mid.as_str()) {
            line.port = "0".into();
        }
        let Some((_, name, comes)) = moves.iter().find(|(m, ..)| *m == mid) else { continue };
        let repeats = named(line).and_then(|(_, r)| r);
        let other = |id: &str| match id.parse::<u32>() {
            Ok(n) if n == *name || Some(n) == repeats => comes.wrapping_add(n.wrapping_sub(*name)).to_string(),
            _ => id.to_string(),
        };
        for a in line.attributes.iter_mut().filter(|a| a.name == "ssrc" || a.name == "ssrc-group") {
            if let Some(v) = &mut a.value {
                *v = v.split(' ').map(other).collect::<Vec<_>>().join(" ");
            }
        }
    }
    for a in remote.session.attributes.iter_mut().filter(|a| a.name == "group") {
        if let Some(v) = &mut a.value {
            *v = v.split(' ').filter(|m| !refused.contains(m)).collect::<Vec<_>>().join(" ");
        }
    }
    Ok(sdp::write(&remote))
}

/// `remote` with no stream named on that line.
fn unnamed(remote: &str, mid: &str) -> Result<String> {
    let mut remote = sdp::parse(remote).map_err(|e| anyhow!("{e}"))?;
    for line in remote.media.iter_mut().filter(|l| l.mid() == Some(mid)) {
        line.attributes.retain(|a| a.name != "ssrc" && a.name != "ssrc-group");
    }
    Ok(sdp::write(&remote))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REMOTE: &str = "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 1 2\r\nm=video 9 UDP/TLS/RTP/SAVPF 102 103\r\nc=IN IP4 0.0.0.0\r\na=mid:1\r\na=sendrecv\r\na=ssrc-group:FID 400 450\r\na=ssrc:400 cname:a\r\na=ssrc:450 cname:a\r\nm=video 9 UDP/TLS/RTP/SAVPF 102 103\r\nc=IN IP4 0.0.0.0\r\na=mid:2\r\na=sendrecv\r\na=ssrc-group:FID 500 550\r\na=ssrc:500 cname:a\r\na=ssrc:550 cname:a\r\n";

    #[test]
    fn a_camera_read_and_not_shown_is_stuck() {
        assert!(stuck(Some((7, 10, 1)), Some((7, 25, 1))));
        // it comes out; nothing is read; another stream; the first look
        assert!(!stuck(Some((7, 10, 1)), Some((7, 25, 2))));
        assert!(!stuck(Some((7, 10, 1)), Some((7, 12, 1))));
        assert!(!stuck(Some((7, 10, 1)), Some((8, 25, 1))));
        assert!(!stuck(None, Some((7, 25, 0))) && !stuck(Some((7, 10, 1)), None));
    }

    #[test]
    fn a_line_forgets_its_stream() {
        let new = unnamed(REMOTE, "1").unwrap();
        assert!(!new.contains("ssrc:4") && new.contains("ssrc:500") && new.contains("a=mid:1"), "{new}");
        assert_eq!(new.matches("ssrc-group").count(), 1);
    }

    #[test]
    fn a_line_follows_the_stream_that_comes() {
        let s = |mid: &str, ssrc, last_ms, pictures| Inbound { mid: mid.into(), ssrc, last_ms, pictures };
        assert_eq!(moved(REMOTE, &[s("1", 407, 9000.0, 30), s("1", 400, 100.0, 30)]), vec![("1".to_string(), 400, 407)]);
        // the named one still comes; another line's; the named one alone; too soon to say
        assert!(moved(REMOTE, &[s("1", 407, 9000.0, 30), s("1", 400, 8900.0, 30)]).is_empty());
        assert!(moved(REMOTE, &[s("1", 500, 9000.0, 30)]).is_empty());
        assert!(moved(REMOTE, &[s("1", 400, 9000.0, 30)]).is_empty());
        assert!(moved(REMOTE, &[s("1", 407, 9000.0, 2)]).is_empty());
        let refused = REMOTE.replace("m=video 9 UDP/TLS/RTP/SAVPF 102 103\r\nc=IN IP4 0.0.0.0\r\na=mid:2", "m=video 0 UDP/TLS/RTP/SAVPF 102 103\r\nc=IN IP4 0.0.0.0\r\na=mid:2");
        let new = renamed(REMOTE, &refused, &[("1".into(), 400, 407)]).unwrap();
        assert!(new.contains("a=ssrc-group:FID 407 457\r\n") && new.contains("a=ssrc:457 cname:a\r\n") && !new.contains("400"));
        assert!(new.contains("a=ssrc-group:FID 500 550\r\n") && new.contains("a=group:BUNDLE 1\r\n") && new.contains("m=video 0 "));
    }

    #[test]
    fn directions_change_by_line() {
        let new = with_directions(REMOTE, |mid| (mid == "2").then_some("inactive"));
        assert_eq!((direction_of(&new, "1").as_deref(), direction_of(&new, "2").as_deref()), (Some("sendrecv"), Some("inactive")));
        assert_eq!(new.len(), REMOTE.len());
        assert_eq!(direction_of(&new, "7"), None);
    }
}
