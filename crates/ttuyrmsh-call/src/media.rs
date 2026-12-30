//! The audio side of a call: libwebrtc's peer connection, one audio line,
//! the microphone (or a test tone) out and the call's sound in.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use libwebrtc::audio_frame::AudioFrame;
use libwebrtc::audio_source::native::NativeAudioSource;
use libwebrtc::audio_source::AudioSourceOptions;
use libwebrtc::audio_track::RtcAudioTrack;
use libwebrtc::media_stream_track::MediaStreamTrack;
use libwebrtc::peer_connection::{AnswerOptions, OfferOptions, IceGatheringState, PeerConnection, PeerConnectionState};
use libwebrtc::peer_connection_factory::native::PeerConnectionFactoryExt;
use libwebrtc::peer_connection_factory::{IceServer, PeerConnectionFactory, RtcConfiguration};
use libwebrtc::rtp_parameters::RtpCodecCapability;
use libwebrtc::rtp_transceiver::{RtpTransceiver, RtpTransceiverDirection, RtpTransceiverInit};
use libwebrtc::session_description::{SdpType, SessionDescription};
use libwebrtc::stats::RtcStats;
use libwebrtc::video_source::native::NativeVideoSource;
use libwebrtc::video_source::VideoResolution;
use libwebrtc::video_stream::native::NativeVideoStream;
use libwebrtc::video_track::RtcVideoTrack;
use libwebrtc::MediaType;

use crate::devices::{Device, Devices, listed};
use crate::candidates::{default_route_addresses, is_udp_relay, with_candidates, SdpKind};
use crate::sdp::{self, OfferPlan, SignaledOffer};
use crate::signal::Relay;

#[path = "direct.rs"]
mod direct;

/// What we send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// the computer's microphone, and the call's sound on its speakers
    Device,
    /// a soft tone, and nothing played: for tests that must stay quiet
    Tone,
}

/// The offer we made, as Teams needs it and as libwebrtc made it.
pub struct Offer {
    pub signaled: SignaledOffer,
    pub browser: String,
}

pub struct Media {
    factory: PeerConnectionFactory,
    config: RtcConfiguration,
    peer: PeerConnection,
    /// the one `peer` replaces, until it connects
    old: Option<PeerConnection>,
    track: RtcAudioTrack,
    source: Source,
    tone: Option<Arc<AtomicBool>>,
    offer: Option<Offer>,
    /// the others' cameras, when we take them
    video: Option<Arc<video::Received>>,
    /// ours, when we send one: its track, and its producer's switch
    camera: Option<(RtcVideoTrack, Arc<AtomicBool>)>,
    /// a real camera's last sign of life (none: the test picture)
    camera_pulse: Option<crate::camera::Pulse>,
    /// the size it sends
    camera_size: (u32, u32),
    /// the most the mixer takes of our camera, as it last said
    camera_ask: crate::signal::PictureAsk,
    /// a clip is in the camera's place: the camera goes on, unseen
    covered: Arc<AtomicBool>,
    /// that clip: its track, its switch, its size
    shown: Option<(RtcVideoTrack, Arc<AtomicBool>, (u32, u32))>,
    /// a clip in the microphone's place, and whether that one was open
    played: Option<(RtcAudioTrack, Arc<AtomicBool>, bool)>,
    /// our camera's line: it is offered sending, a picture or not
    camera_line: Option<RtpTransceiver>,
    /// the shared screens' line (others', and ours)
    share_line: Option<RtpTransceiver>,
    /// our screen, while shared
    screen: Option<Shown>,
    /// the one being chosen (its picker is open): it takes `screen`'s place
    picking: Option<Shown>,
    /// the microphone and the speaker picked, by id ("": the system's)
    microphone: String,
    speaker: String,
    /// the microphone is open: another one picked opens at once
    microphone_open: bool,
    /// the call is not heard here
    silent: bool,
    /// when the last sound packet we looked at came
    last_voice: i64,
    gathered: Arc<Gathered>,
    /// the other side is someone's computer, not Teams' mixer: our SDP says
    /// where to reach us
    direct: bool,
    /// an offer of ours during such a call, till it is answered
    again: Option<Offer>,
    /// which of its lines are for a shared screen
    share_mids: Vec<String>,
}

/// A screen of ours: its track, its capture's switch, and whether it
/// stopped by itself.
type Shown = (RtcVideoTrack, Arc<AtomicBool>, Arc<AtomicBool>);

/// The ways to reach us, as libwebrtc finds them.
#[derive(Default)]
struct Gathered {
    found: std::sync::Mutex<Vec<String>>,
    /// a UDP relay came: what else comes after is slower and rarely better
    relay: std::sync::Mutex<Option<std::time::Instant>>,
    /// nothing else to find
    all: AtomicBool,
}

impl Gathered {
    /// All of them, once a relay came (and a moment more), or five seconds.
    async fn wait(&self) -> Vec<String> {
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(5) && !self.all.load(Ordering::SeqCst) {
            let relay = *self.relay.lock().unwrap_or_else(|e| e.into_inner());
            if relay.is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(200)) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        // the ones of a call don't change: a camera's offer waits for nothing
        self.all.store(true, Ordering::SeqCst);
        self.found.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// What our camera line sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoOut {
    /// a moving test pattern: for tests that must not open the camera
    Pattern,
    /// the webcam: its number or path, none for the first
    Camera(Option<String>),
}

/// A moment's counts, from libwebrtc's stats.
#[derive(Debug, Default, Clone, Copy)]
pub struct Counts {
    pub packets_sent: u64,
    pub packets_received: u64,
    pub bytes_received: u64,
    /// 0..1, the last moment's loudness of what came in
    pub level_in: f64,
    /// seconds of sound that came in, weighted by loudness
    pub energy_in: f64,
    /// pictures of the others' cameras shown so far
    pub video_frames: u64,
    /// video packets that came in, and the lines that carry them
    pub video_packets: u64,
    pub video_tracks: u64,
    /// our camera's and our screen's pictures, as they go out
    pub video_out: VideoSent,
}

/// The pictures we send, all lines together.
#[derive(Debug, Default, Clone, Copy)]
pub struct VideoSent {
    pub frames: u32,
    /// whole pictures: what a new viewer, or one who lost packets, waits for
    pub keys: u32,
    /// times a whole one was asked for, and packets asked again
    pub asked: u32,
    pub nacks: u32,
    pub size: (u32, u32),
    pub fps: f64,
    /// bits a second the encoder aims at
    pub bitrate: f64,
    /// seconds held back by a slow line, and by a slow computer
    pub slow_line: f64,
    pub slow_computer: f64,
}

impl Media {
    pub fn new(relay: &Relay, source: Source) -> Result<Media> {
        let factory = PeerConnectionFactory::default();
        let mut config = RtcConfiguration::default();
        config.ice_servers = vec![IceServer { urls: relay.urls(), username: relay.username.clone(), password: relay.password.clone() }];
        let peer = factory.create_peer_connection(config.clone()).map_err(|e| anyhow!("call: audio: {e}"))?;
        let gathered = Arc::new(Gathered::default());
        let found = gathered.clone();
        peer.on_ice_candidate(Some(Box::new(move |c| {
            if c.sdp_mline_index() != 0 {
                return;
            }
            let text = c.candidate();
            if is_udp_relay(&text) {
                found.relay.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(std::time::Instant::now);
            }
            found.found.lock().unwrap_or_else(|e| e.into_inner()).push(text);
        })));
        let done = gathered.clone();
        peer.on_ice_gathering_state_change(Some(Box::new(move |s| done.all.store(s == IceGatheringState::Complete, Ordering::SeqCst))));
        let (track, tone) = match source {
            Source::Device => {
                if !factory.acquire_platform_adm() {
                    return Err(anyhow!("call: no audio device"));
                }
                (factory.create_device_audio_track_with_options("microphone", true, true), None)
            }
            Source::Tone => {
                let options = AudioSourceOptions { echo_cancellation: false, noise_suppression: false, auto_gain_control: false };
                let native = NativeAudioSource::new(options, 48_000, 1, 0);
                let running = Arc::new(AtomicBool::new(true));
                tokio::spawn(tone(native.clone(), running.clone()));
                (factory.create_audio_track("microphone", native), Some(running))
            }
        };
        factory.set_adm_playout_enabled(source == Source::Device);
        Ok(Media { factory, config, peer, old: None, track, source, tone, offer: None, video: None, camera: None, camera_pulse: None, camera_size: (0, 0), camera_ask: Default::default(), covered: Default::default(), shown: None, played: None, camera_line: None, share_line: None, screen: None, picking: None, microphone: String::new(), speaker: String::new(), microphone_open: false, silent: false, last_voice: 0, gathered, direct: false, again: None, share_mids: Vec::new() })
    }

    /// We take the others' cameras too: lines for them in the offer, and
    /// their pictures counted (and the last one kept in `shot`, if given).
    pub fn receive_video(&mut self, shot: Option<std::path::PathBuf>, pictures: Option<video::Sink>) {
        let received = Arc::new(video::Received::new(shot, pictures.map(|s| Arc::new(video::Pictures::new(s)))));
        let pumps = received.clone();
        // libwebrtc calls back on its own thread, outside the runtime
        let runtime = tokio::runtime::Handle::current();
        self.peer.on_track(Some(Box::new(move |event| {
            if let MediaStreamTrack::Video(track) = event.track {
                let mid = event.transceiver.mid().unwrap_or_default();
                let received = pumps.clone();
                // a camera on again comes on the line it had
                if !received.fresh(&mid) {
                    return;
                }
                received.tracks.fetch_add(1, Ordering::Relaxed);
                let (line, reader) = (mid.clone(), received.clone());
                let reading = runtime.spawn(async move {
                    use futures_util::StreamExt;
                    let mut frames = NativeVideoStream::new(track);
                    while let Some(frame) = frames.next().await {
                        reader.frame(&mid, frame);
                    }
                });
                received.read_by(&line, reading.abort_handle());
            }
        })));
        self.video = Some(received);
    }

    /// Whether we take video (the others' cameras, and so a camera line).
    pub fn takes_video(&self) -> bool {
        self.video.is_some()
    }

    /// Where the pictures go, when someone shows them.
    pub fn pictures(&self) -> Option<Arc<video::Pictures>> {
        self.video.as_ref().and_then(|v| v.pictures.clone())
    }

    /// Whether our camera line carries a picture.
    pub fn sends_video(&self) -> bool {
        self.camera.is_some()
    }

    /// Our camera is on and gives no more pictures.
    pub fn camera_stopped(&self) -> bool {
        self.camera.is_some() && self.camera_pulse.as_ref().is_some_and(|p| p.stopped())
    }

    /// We send a camera too (and so take the others'): a track on our
    /// camera line, fed by `out`.
    pub fn send_video(&mut self, out: VideoOut) -> Result<()> {
        if self.video.is_none() {
            self.receive_video(None, None);
        }
        let pictures = self.video.as_ref().and_then(|v| v.pictures.clone());
        if self.camera.is_some() {
            return Ok(());
        }
        let running = Arc::new(AtomicBool::new(true));
        self.camera_pulse = None;
        let source = match out {
            VideoOut::Pattern => {
                // TTUYRMSH_TEST_PICTURE=1280x720: as a camera of that size
                let asked = std::env::var("TTUYRMSH_TEST_PICTURE").ok().and_then(|s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))));
                let (w, h): (u32, u32) = asked.unwrap_or((640, 360));
                let source = NativeVideoSource::new(VideoResolution { width: w, height: h }, false);
                tokio::spawn(video::pattern(source.clone(), w, h, running.clone(), pictures));
                self.camera_size = (w, h);
                source
            }
            VideoOut::Camera(device) => {
                let (w, h) = crate::camera::WANT;
                let pulse = crate::camera::Pulse::default();
                let source = NativeVideoSource::new(VideoResolution { width: w, height: h }, false);
                self.camera_size = crate::camera::start(device, source.clone(), running.clone(), pulse.clone(), self.covered.clone(), pictures)?;
                self.camera_pulse = Some(pulse);
                source
            }
        };
        let track = self.factory.create_video_track("camera", source);
        if let Some(line) = &self.camera_line {
            if let Err(e) = line.sender().set_track(Some(MediaStreamTrack::Video(track.clone()))) {
                running.store(false, Ordering::Relaxed);
                return Err(anyhow!("the camera: {e}"));
            }
        }
        self.camera = Some((track, running));
        // another camera may have another size
        if self.camera_ask != Default::default() {
            let _ = self.fit_camera();
        }
        Ok(())
    }

    /// A source for our screen and what its capture needs (screen::start,
    /// which waits for the picker: off the runtime). One shared already stays
    /// until this one is chosen.
    pub fn prepare_screen(&mut self) -> Option<(NativeVideoSource, Arc<AtomicBool>, Arc<AtomicBool>, Option<Arc<video::Pictures>>)> {
        if self.share_line.is_none() {
            return None;
        }
        self.stop_picking();
        let source = NativeVideoSource::new(VideoResolution { width: 1920, height: 1080 }, true);
        let track = self.factory.create_video_track("screen", source.clone());
        let (running, ended) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let pictures = self.video.as_ref().and_then(|v| v.pictures.clone());
        if let Some(p) = &pictures {
            p.big("screen");
        }
        self.picking = Some((track, running.clone(), ended.clone()));
        Some((source, running, ended, pictures))
    }

    /// The screen was chosen: its picture goes on the share line.
    pub fn attach_screen(&mut self) -> Result<()> {
        let (Some((track, _, _)), Some(line)) = (&self.picking, &self.share_line) else { bail!("not sharing") };
        line.sender().set_track(Some(MediaStreamTrack::Video(track.clone()))).map_err(|e| anyhow!("the screen: {e}"))?;
        if let Some((_, running, _)) = std::mem::replace(&mut self.screen, self.picking.take()) {
            running.store(false, Ordering::Relaxed);
        }
        Ok(())
    }

    /// The one being chosen is given up; what is shared goes on.
    pub fn stop_picking(&mut self) {
        if let Some((_, running, _)) = self.picking.take() {
            running.store(false, Ordering::Relaxed);
        }
    }

    pub fn stop_screen(&mut self) {
        self.stop_picking();
        if let Some((_, running, _)) = self.screen.take() {
            running.store(false, Ordering::Relaxed);
            if let Some(line) = &self.share_line {
                let _ = line.sender().set_track(None);
            }
        }
    }

    /// Our screen goes out now.
    pub fn sharing(&self) -> bool {
        self.screen.is_some()
    }

    /// Our screen asked for (its picker open, or shared).
    pub fn screen_busy(&self) -> bool {
        self.screen.is_some() || self.picking.is_some()
    }

    /// Another screen's picker is open.
    pub fn picking(&self) -> bool {
        self.picking.is_some()
    }

    /// It stopped by itself (the window closed, the system's "stop").
    pub fn screen_ended(&self) -> bool {
        self.screen.as_ref().is_some_and(|(_, _, e)| e.load(Ordering::SeqCst))
    }

    pub fn share_mid(&self) -> Option<String> {
        self.share_line.as_ref().and_then(|t| t.mid())
    }

    /// Our camera off: the camera closes, its line stays (sending nothing).
    pub fn stop_video(&mut self) {
        if let Some((_, running)) = self.camera.take() {
            running.store(false, Ordering::Relaxed);
        }
        if let Some(line) = &self.camera_line {
            let _ = line.sender().set_track(None);
        }
    }

    /// A clip in the camera's place, on or off; `ended` is told when it
    /// comes to its end by itself (call [`Media::stop_show`] then).
    pub fn show(&mut self, path: &std::path::Path, ended: crate::clip::Ended) -> Result<()> {
        let Some(line) = self.camera_line.clone() else { bail!("this call takes no picture of ours") };
        let picture = crate::clip::picture(path)?;
        self.stop_show();
        let size = picture.size;
        let source = NativeVideoSource::new(VideoResolution { width: size.0, height: size.1 }, false);
        let track = self.factory.create_video_track("clip", source.clone());
        line.sender().set_track(Some(MediaStreamTrack::Video(track.clone()))).map_err(|e| anyhow!("{e}"))?;
        let running = Arc::new(AtomicBool::new(true));
        self.covered.store(true, Ordering::Relaxed);
        self.shown = Some((track, running.clone(), size));
        let _ = self.fit_camera();
        if let Err(e) = crate::clip::show(picture, source, running, self.pictures(), ended) {
            self.stop_show();
            return Err(e);
        }
        Ok(())
    }

    /// The camera back in its place (or nothing, if it is off). False: no
    /// clip was there.
    pub fn stop_show(&mut self) -> bool {
        let Some((_, running, _)) = self.shown.take() else { return false };
        running.store(false, Ordering::Relaxed);
        if let Some(line) = &self.camera_line {
            let _ = line.sender().set_track(self.camera.as_ref().map(|(t, _)| MediaStreamTrack::Video(t.clone())));
        }
        self.covered.store(false, Ordering::Relaxed);
        let _ = self.fit_camera();
        true
    }

    pub fn showing(&self) -> bool {
        self.shown.is_some()
    }

    /// A sound in the microphone's place, as [`Media::show`]. The microphone
    /// closes meanwhile: WebRTC would send what it hears in the same line.
    pub fn play(&mut self, path: &std::path::Path, ended: crate::clip::Ended) -> Result<()> {
        let samples = crate::clip::sound(path)?;
        self.stop_play();
        let options = AudioSourceOptions { echo_cancellation: false, noise_suppression: false, auto_gain_control: false };
        let source = NativeAudioSource::new(options, crate::clip::RATE, 1, 0);
        let track = self.factory.create_audio_track("clip", source.clone());
        let open = std::mem::take(&mut self.microphone_open);
        if open {
            self.factory.set_adm_recording_enabled(false);
            self.factory.stop_recording();
        }
        let running = Arc::new(AtomicBool::new(true));
        self.played = Some((track.clone(), running.clone(), open));
        if let Err(e) = self.say_with(&track) {
            self.stop_play();
            return Err(e);
        }
        tokio::spawn(crate::clip::play(samples, source, running, ended));
        Ok(())
    }

    /// The microphone back, muted or not as it was. False: nothing played.
    pub fn stop_play(&mut self) -> bool {
        let Some((_, running, open)) = self.played.take() else { return false };
        running.store(false, Ordering::Relaxed);
        let _ = self.say_with(&self.track);
        if open {
            self.open_microphone();
        }
        true
    }

    pub fn playing(&self) -> bool {
        self.played.is_some()
    }

    /// What goes out in our voice's line.
    fn say_with(&self, track: &RtcAudioTrack) -> Result<()> {
        for peer in [Some(&self.peer), self.old.as_ref()].into_iter().flatten() {
            // told by what it receives: asking a sender with no track (a camera
            // that is off) for its track crashes libwebrtc's wrapper
            for t in peer.transceivers() {
                if matches!(t.receiver().track(), Some(MediaStreamTrack::Audio(_))) {
                    t.sender().set_track(Some(MediaStreamTrack::Audio(track.clone()))).map_err(|e| anyhow!("{e}"))?;
                }
            }
        }
        Ok(())
    }

    /// The mixer's ask of our camera: its size, and a whole picture at once
    /// if it waits for one (someone new watches).
    pub fn camera_asked(&mut self, ask: crate::signal::PictureAsk) -> Result<()> {
        let whole = ask.whole;
        self.camera_ask = ask;
        self.fit_camera()?;
        if let (Some(line), true, true) = (&self.camera_line, whole, self.camera.is_some() || self.shown.is_some()) {
            line.sender().generate_key_frame(&[]).map_err(|e| anyhow!("the camera: {e}"))?;
        }
        Ok(())
    }

    fn fit_camera(&self) -> Result<()> {
        let Some(line) = self.camera_line.as_ref().filter(|_| self.camera.is_some() || self.shown.is_some()) else { return Ok(()) };
        let (w, h) = self.camera_size();
        let (by, fps) = self.camera_ask.fit(w, h);
        // in a 1:1 nothing goes before they agreed: what comes too early can
        // leave them with a dark picture (`follow_pictures`)
        let agreed = !self.direct || self.picture_agreed();
        let mut p = line.sender().parameters();
        for e in &mut p.encodings {
            e.active = agreed;
            e.scale_resolution_down_by = Some(by);
            e.max_framerate = fps;
            e.max_bitrate = self.camera_ask.max_bitrate.filter(|n| *n > 0);
        }
        line.sender().set_parameters(p).map_err(|e| anyhow!("the camera: {e}"))
    }

    /// The same for our screen, which keeps its size.
    pub fn screen_asked(&self, ask: &crate::signal::PictureAsk) -> Result<()> {
        if let (Some(line), true, true) = (&self.share_line, ask.whole, self.screen.is_some()) {
            line.sender().generate_key_frame(&[]).map_err(|e| anyhow!("the screen: {e}"))?;
        }
        Ok(())
    }

    /// The size our camera sends, or the clip in its place.
    pub fn camera_size(&self) -> (u32, u32) {
        self.shown.as_ref().map_or(self.camera_size, |(_, _, size)| *size)
    }

    /// The pictures' codecs: (to send, to receive).
    fn h264(&self) -> (Vec<RtpCodecCapability>, Vec<RtpCodecCapability>) {
        let only = |caps: libwebrtc::rtp_parameters::RtpCapabilities| {
            caps.codecs.into_iter().filter(|c| matches!(c.mime_type.to_ascii_lowercase().as_str(), "video/h264" | "video/rtx")).collect::<Vec<_>>()
        };
        (only(self.factory.get_rtp_sender_capabilities(MediaType::Video)), only(self.factory.get_rtp_receiver_capabilities(MediaType::Video)))
    }

    /// One more line for our camera, on the connection we have.
    fn add_camera_line(&self) -> Result<RtpTransceiver> {
        let init = RtpTransceiverInit { direction: RtpTransceiverDirection::SendRecv, stream_ids: vec!["camera".to_string()], send_encodings: Vec::new() };
        let t = self.peer.add_transceiver_for_media(MediaType::Video, init).map_err(|e| anyhow!("the camera: {e}"))?;
        t.set_codec_preferences(self.h264().0).map_err(|e| anyhow!("the camera: {e}"))?;
        Ok(t)
    }

    /// The offer for a new call: one audio line and, if we take video, a
    /// camera line (ours, quiet for now) and [`video::SLOTS`] lines for the
    /// others' cameras, as Teams web; in Teams' dialect.
    pub async fn offer(&mut self) -> Result<&Offer> {
        let init = RtpTransceiverInit { direction: RtpTransceiverDirection::SendRecv, stream_ids: vec!["microphone".into()], send_encodings: Vec::new() };
        self.peer.add_transceiver(MediaStreamTrack::Audio(self.track.clone()), init).map_err(|e| anyhow!("call: audio: {e}"))?;
        let mut share = None;
        if self.video.is_some() {
            let (sending, receiving) = self.h264();
            // a 1:1 has one line, for both cameras
            for n in 0..=if self.direct { 0 } else { video::SLOTS } {
                let (direction, stream_ids, codecs) = if n == 0 {
                    (RtpTransceiverDirection::SendRecv, vec!["camera".to_string()], sending.clone())
                } else {
                    (RtpTransceiverDirection::RecvOnly, Vec::new(), receiving.clone())
                };
                let init = RtpTransceiverInit { direction, stream_ids, send_encodings: Vec::new() };
                let t = match (&self.camera, n) {
                    (Some((track, _)), 0) => self.peer.add_transceiver(MediaStreamTrack::Video(track.clone()), init),
                    _ => self.peer.add_transceiver_for_media(MediaType::Video, init),
                }
                .map_err(|e| anyhow!("call: video: {e}"))?;
                t.set_codec_preferences(codecs).map_err(|e| anyhow!("call: video: {e}"))?;
                if n == 0 {
                    self.camera_line = Some(t);
                }
            }
            // the shared screen's: offered sending, as the web client's
            let init = RtpTransceiverInit { direction: RtpTransceiverDirection::SendRecv, stream_ids: vec!["screen".to_string()], send_encodings: Vec::new() };
            let t = self.peer.add_transceiver_for_media(MediaType::Video, init).map_err(|e| anyhow!("call: video: {e}"))?;
            t.set_codec_preferences(sending.clone()).map_err(|e| anyhow!("call: video: {e}"))?;
            share = Some(t);
        }
        let offer = self
            .peer
            .create_offer(OfferOptions { offer_to_receive_audio: true, offer_to_receive_video: self.video.is_some(), ..OfferOptions::default() })
            .await
            .map_err(|e| anyhow!("call: audio offer: {e}"))?;
        let mut browser = sdp::with_teams_red_payload(&offer.to_string());
        if self.direct {
            // it starts with sound; a camera is a new offer (offer_again)
            browser = direct::with_directions(&browser, |_| Some("inactive"));
        }
        let desc = SessionDescription::parse(&browser, SdpType::Offer).map_err(|e| anyhow!("call: audio offer: {e:?}"))?;
        self.peer.set_local_description(desc).await.map_err(|e| anyhow!("call: audio offer: {e}"))?;
        let mut numbers = rand::random::<u32>;
        let share_mid = share.as_ref().and_then(|t: &RtpTransceiver| t.mid());
        self.share_mids = share_mid.iter().cloned().collect();
        if !self.direct {
            self.share_line = share;
        }
        if let (Some(mid), Some(v)) = (&share_mid, &self.video) {
            if let Some(p) = &v.pictures {
                p.big(mid);
            }
        }
        let plan = OfferPlan { screen_share_mids: share_mid.into_iter().collect(), ..OfferPlan::default() };
        let signaled = sdp::to_teams_offer(&browser, &plan, &mut numbers).map_err(|e| anyhow!("call: {e}"))?;
        Ok(self.offer.insert(Offer { signaled, browser }))
    }

    /// The offer of a 1:1 call, which goes to their computer: it says where
    /// to reach us. As Teams needs it.
    pub async fn offer_direct(&mut self) -> Result<String> {
        self.direct = true;
        let sdp = self.offer().await?.signaled.sdp.clone();
        self.reachable(&sdp, SdpKind::Offer).await
    }

    /// `sdp` with the ways to reach us written in.
    async fn reachable(&self, sdp: &str, kind: SdpKind) -> Result<String> {
        with_candidates(sdp, &self.gathered.wait().await, kind, default_route_addresses).map_err(|e| anyhow!("call: {e}"))
    }

    /// Applies Teams' answer to our offer.
    pub async fn answered(&self, teams_sdp: &str) -> Result<()> {
        let offer = self.offer.as_ref().ok_or_else(|| anyhow!("call: an answer before the offer"))?;
        let answer = sdp::to_browser_answer(teams_sdp, &offer.signaled, &offer.browser).map_err(|e| anyhow!("call: {e}"))?;
        let desc = SessionDescription::parse(&answer, SdpType::Answer).map_err(|e| anyhow!("call: answer: {e:?}"))?;
        self.peer.set_remote_description(desc).await.map_err(|e| anyhow!("call: answer: {e}"))
    }

    /// Our lines for the others' cameras, as Teams' answer numbers them:
    /// (our mid, Teams' stream id), the first camera line (ours) left out.
    pub fn video_slots(&self, teams_sdp: &str) -> Vec<(String, u32)> {
        let Some(offer) = &self.offer else { return Vec::new() };
        let Ok(lines) = sdp::stream_lines(teams_sdp, &offer.signaled.lines) else { return Vec::new() };
        lines
            .into_iter()
            .filter(|l| l.role == sdp::LineRole::MainVideo)
            .skip(1)
            .filter_map(|l| Some((l.browser_mid, l.source_stream_id?)))
            .collect()
    }

    /// The shared screen's line and its stream, from Teams' answer.
    pub fn share_slot(&self, teams_sdp: &str) -> Option<(String, u32)> {
        let offer = self.offer.as_ref()?;
        let lines = sdp::stream_lines(teams_sdp, &offer.signaled.lines).ok()?;
        // a folded share line is several of ours: only its last one has the stream
        lines.into_iter().filter(|l| l.role == sdp::LineRole::ScreenShare).filter_map(|l| Some((l.browser_mid, l.source_stream_id?))).next_back()
    }

    /// Our camera's line, as Teams and we name it (its first main video).
    pub fn camera_mid(&self, teams_sdp: &str) -> Option<String> {
        let offer = self.offer.as_ref()?;
        let lines = sdp::stream_lines(teams_sdp, &offer.signaled.lines).ok()?;
        lines.into_iter().find(|l| l.role == sdp::LineRole::MainVideo).map(|l| l.browser_mid)
    }

    /// Answers an offer Teams makes during the call: our SDP, in its
    /// dialect. We take its audio; its camera too in a 1:1, else no video.
    pub async fn answer(&mut self, teams_offer: &str, new_peer: bool) -> Result<String> {
        let sdp = self.answer_on(teams_offer, new_peer, new_peer).await?;
        if new_peer {
            // Teams' mixer takes the call over (someone else comes in)
            self.direct = false;
            self.camera_line = None;
        }
        let _ = self.fit_camera();
        self.reachable_answer(sdp).await
    }

    async fn reachable_answer(&self, sdp: String) -> Result<String> {
        if !self.direct {
            return Ok(sdp);
        }
        self.reachable(&sdp::with_full_hd_screens(&sdp, true).map_err(|e| anyhow!("call: {e}"))?, SdpKind::Answer).await
    }

    /// `first`: this connection has no sound of ours yet.
    async fn answer_on(&mut self, teams_offer: &str, new_peer: bool, first: bool) -> Result<String> {
        let before = if new_peer { None } else { self.peer.current_remote_description().or_else(|| self.peer.current_local_description()).map(|d| d.to_string()) };
        let remote = sdp::from_teams_offer_after(teams_offer, before.as_deref(), &self.share_mids).map_err(|e| anyhow!("call: {e}"))?;
        if !new_peer {
            self.forget_ended_lines();
        }
        let fail = |what: &str, e: String| anyhow!("call: {what}: {e}");
        let desc = SessionDescription::parse(&remote.browser_sdp, SdpType::Offer).map_err(|e| fail("Teams' offer", format!("{e:?}")))?;
        let peer = if new_peer { self.factory.create_peer_connection(self.config.clone()).map_err(|e| fail("audio", e.to_string()))? } else { self.peer.clone() };
        let answer = async {
            peer.set_remote_description(desc).await.map_err(|e| fail("Teams' offer", e.to_string()))?;
            let mut camera = None;
            if self.direct && self.video.is_some() && !new_peer {
                camera = self.meet_camera(&remote)?;
            } else {
                for t in peer.transceivers() {
                    if matches!(t.receiver().track(), Some(MediaStreamTrack::Video(_))) {
                        let _ = t.stop();
                    }
                }
            }
            if first {
                peer.add_track(MediaStreamTrack::Audio(self.played.as_ref().map_or(&self.track, |(t, ..)| t).clone()), &["microphone"]).map_err(|e| fail("audio", e.to_string()))?;
            }
            let mut answer = peer.create_answer(AnswerOptions::default()).await.map_err(|e| fail("our answer", e.to_string()))?.to_string();
            if let Some(mid) = camera.filter(|_| !self.picture_wanted()) {
                let now = direct::direction_of(&answer, &mid);
                answer = direct::with_directions(&answer, |m| (m == mid).then_some(match now.as_deref() {
                    Some("sendrecv" | "recvonly") => "recvonly",
                    _ => "inactive",
                }));
            }
            if self.direct && !new_peer {
                answer = direct::with_directions(&answer, |m| self.share_mids.iter().any(|s| s == m).then(|| self.screen_direction(direct::direction_of(&remote.browser_sdp, m).as_deref())));
            }
            let desc = SessionDescription::parse(&answer, SdpType::Answer).map_err(|e| fail("our answer", format!("{e:?}")))?;
            peer.set_local_description(desc).await.map_err(|e| fail("our answer", e.to_string()))?;
            let mut numbers = rand::random::<u32>;
            Ok(sdp::to_teams_answer(&answer, &remote, &mut numbers).map_err(|e| anyhow!("call: {e}"))?.sdp)
        }
        .await;
        if new_peer {
            match &answer {
                // the old one plays until the new one connects
                Ok(_) => {
                    let replaced = std::mem::replace(&mut self.peer, peer);
                    if self.old.is_none() {
                        self.old = Some(replaced);
                    } else {
                        replaced.close();
                    }
                }
                Err(_) => peer.close(),
            }
        }
        answer
    }

    /// Answers the offer of a call that rings: its sound, and its camera when
    /// it is a 1:1 and we take video.
    pub async fn take(&mut self, offer: &str, from_mixer: bool) -> Result<String> {
        self.direct = !from_mixer;
        let sdp = self.answer_on(offer, false, true).await?;
        let _ = self.fit_camera();
        self.reachable_answer(sdp).await
    }

    /// Closes the connection the current one replaced, once it can.
    pub fn settle(&mut self) {
        if self.peer.connection_state() == PeerConnectionState::Connected {
            if let Some(old) = self.old.take() {
                old.close();
            }
        }
    }

    /// The connection broke, and libwebrtc gave up on it.
    pub fn failed(&self) -> bool {
        self.peer.connection_state() == PeerConnectionState::Failed
    }

    /// The microphone opened, once the call is up (opening it before
    /// blocks libwebrtc's worker, and with it the offer: rusty-teams does
    /// the same). What happened, in words for the log.
    pub fn open_microphone(&mut self) -> String {
        if self.source != Source::Device {
            return "no microphone (a tone)".into();
        }
        let devices = self.factory.recording_devices();
        if devices <= 0 {
            return "no microphone found".into();
        }
        self.factory.set_adm_recording_enabled(true);
        self.microphone_open = true;
        // one picked before and not plugged in now: the system's
        let index = place(&self.microphones(), &self.microphone).unwrap_or(0);
        let (picked, init, started) = self.record_from(index);
        format!("microphone: {devices} device(s), picked {picked}, init {init}, started {started}")
    }

    fn record_from(&self, index: u16) -> (bool, bool, bool) {
        self.factory.stop_recording();
        (self.factory.set_recording_device(index), self.factory.init_recording(), self.factory.start_recording())
    }

    fn play_on(&self, index: u16) -> bool {
        // a device only changes while nothing plays
        let playing = self.factory.playout_is_initialized();
        if playing {
            self.factory.stop_playout();
        }
        let picked = self.factory.set_playout_device(index);
        picked & (!playing || (self.factory.init_playout() && self.factory.start_playout()))
    }

    fn microphones(&self) -> Vec<Device> {
        let f = &self.factory;
        listed((0..f.recording_devices().max(0) as u16).map(|i| f.recording_device_name(i)), true)
    }

    fn speakers(&self) -> Vec<Device> {
        let f = &self.factory;
        listed((0..f.playout_devices().max(0) as u16).map(|i| f.playout_device_name(i)), true)
    }

    /// Another microphone, by its id: at once when one is open, else when it
    /// opens. False: it isn't plugged in, and nothing changes.
    pub fn pick_microphone(&mut self, id: &str) -> Result<bool> {
        if self.source != Source::Device || id == self.microphone {
            return Ok(true);
        }
        let all = self.microphones();
        let Some(index) = place(&all, id) else { return Ok(false) };
        if self.microphone_open && self.record_from(index) != (true, true, true) {
            self.record_from(place(&all, &self.microphone).unwrap_or(0));
            bail!("it did not open");
        }
        self.microphone = id.to_string();
        Ok(true)
    }

    /// Where the call plays, as [`Media::pick_microphone`].
    pub fn pick_speaker(&mut self, id: &str) -> Result<bool> {
        if self.source != Source::Device || id == self.speaker {
            return Ok(true);
        }
        let all = self.speakers();
        let Some(index) = place(&all, id) else { return Ok(false) };
        if !self.play_on(index) {
            self.play_on(place(&all, &self.speaker).unwrap_or(0));
            bail!("it did not open");
        }
        self.speaker = id.to_string();
        Ok(true)
    }

    /// The microphones and speakers, and the ones in use.
    pub fn sound_devices(&self, into: &mut Devices) {
        if self.source != Source::Device {
            return;
        }
        (into.microphones, into.speakers) = (self.microphones(), self.speakers());
        (into.microphone, into.speaker) = (self.microphone.clone(), self.speaker.clone());
        // where the system's choice isn't listed (Windows), the first one records
        if into.microphone.is_empty() {
            into.microphone = into.microphones.first().map(|d| d.id.clone()).unwrap_or_default();
        }
    }

    /// The computer's microphones and speakers, by name.
    pub fn devices(&self) -> (Vec<String>, Vec<String>) {
        let f = &self.factory;
        if !f.acquire_platform_adm() {
            return Default::default();
        }
        let names = |n: i16, name: &dyn Fn(u16) -> String| (0..n.max(0) as u16).map(name).collect();
        let found = (names(f.recording_devices(), &|i| f.recording_device_name(i)), names(f.playout_devices(), &|i| f.playout_device_name(i)));
        f.release_platform_adm();
        found
    }

    /// The microphone off: what goes out is silence.
    pub fn mute(&self, muted: bool) {
        self.track.set_enabled(!muted);
    }

    /// The call heard here or not; the others notice nothing.
    pub fn silence(&mut self, silent: bool) {
        self.silent = silent;
        self.apply_silence();
    }

    /// Again after an offer: a new connection comes with sound of its own.
    pub fn apply_silence(&self) {
        for peer in [Some(&self.peer), self.old.as_ref()].into_iter().flatten() {
            for r in peer.receivers() {
                if let Some(MediaStreamTrack::Audio(t)) = r.track() {
                    t.set_enabled(!self.silent);
                }
            }
        }
    }

    /// The sources that speak now; none of a mixer's, but the one we talk
    /// to (a 1:1's sound): true.
    pub fn voices(&mut self) -> (Vec<u32>, bool) {
        const RECENT_MS: i64 = 400;
        // -dBov: 0 loudest, 127 silence
        const LOUD: u8 = 60;
        let all: Vec<_> = self.peer.receivers().into_iter().filter(|r| matches!(r.track(), Some(MediaStreamTrack::Audio(_)))).flat_map(|r| r.sources()).collect();
        let newest = all.iter().map(|s| s.timestamp_ms).max().unwrap_or(0);
        // in a silence no packets come: the last ones are no news
        if newest == self.last_voice {
            return (Vec::new(), false);
        }
        self.last_voice = newest;
        let mixed = all.iter().any(|s| s.contributing);
        let speak: Vec<u32> = all
            .iter()
            .filter(|s| s.contributing == mixed && newest - s.timestamp_ms <= RECENT_MS && s.audio_level.map_or(s.contributing, |l| l <= LOUD))
            .map(|s| s.source_id)
            .collect();
        let alone = !mixed && !speak.is_empty();
        (speak, alone)
    }

    pub async fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for s in self.peer.get_stats().await.unwrap_or_default() {
            match s {
                RtcStats::InboundRtp(i) if i.stream.kind == "audio" => {
                    c.packets_received += i.received.packets_received;
                    c.bytes_received += i.inbound.bytes_received;
                    c.level_in = c.level_in.max(i.inbound.audio_level);
                    c.energy_in += i.inbound.total_audio_energy;
                }
                RtcStats::InboundRtp(i) if i.stream.kind == "video" => c.video_packets += i.received.packets_received,
                RtcStats::OutboundRtp(o) if o.stream.kind == "audio" => c.packets_sent += o.sent.packets_sent,
                RtcStats::OutboundRtp(o) if o.stream.kind == "video" && o.outbound.frames_sent > 0 => {
                    let (v, o) = (&mut c.video_out, o.outbound);
                    v.frames += o.frames_sent;
                    v.keys += o.key_frames_encoded;
                    v.asked += o.pli_count + o.fir_count;
                    v.nacks += o.nack_count;
                    v.size = (o.frame_width, o.frame_height);
                    v.fps = o.frames_per_second;
                    v.bitrate = o.target_bitrate;
                    let held = |why: &str| o.quality_limitation_durations.get(why).copied().unwrap_or(0.0);
                    v.slow_line += held("bandwidth");
                    v.slow_computer += held("cpu");
                }
                _ => {}
            }
        }
        c.video_frames = self.video.as_ref().map_or(0, |v| v.count());
        c.video_tracks = self.video.as_ref().map_or(0, |v| v.tracks.load(Ordering::Relaxed));
        c
    }

    pub fn connected(&self) -> String {
        format!("{:?}", self.peer.connection_state())
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        if let Some(t) = &self.tone {
            t.store(false, Ordering::Relaxed);
        }
        for running in [self.shown.take().map(|(_, r, _)| r), self.played.take().map(|(_, r, _)| r)].into_iter().flatten() {
            running.store(false, Ordering::Relaxed);
        }
        self.stop_video();
        self.stop_screen();
        self.peer.on_track(None);
        self.peer.on_ice_candidate(None);
        self.peer.on_ice_gathering_state_change(None);
        self.peer.close();
        if let Some(old) = &self.old {
            old.close();
        }
        if self.source == Source::Device {
            self.factory.release_platform_adm();
        }
    }
}

/// Where a device is in its list: the number WebRTC knows it by.
fn place(devices: &[Device], id: &str) -> Option<u16> {
    devices.iter().position(|d| d.id == id).map(|n| n as u16)
}

/// A soft 440 Hz tone, beeping on and off, in 10 ms frames.
async fn tone(source: NativeAudioSource, running: Arc<AtomicBool>) {
    let (rate, per) = (48_000u32, 480usize);
    let mut n: u64 = 0;
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(10));
    while running.load(Ordering::Relaxed) {
        tick.tick().await;
        let on = (n / rate as u64) % 2 == 0;
        let data: Vec<i16> = (0..per)
            .map(|i| {
                let t = (n + i as u64) as f64 / rate as f64;
                if on { ((t * 440.0 * std::f64::consts::TAU).sin() * 4000.0) as i16 } else { 0 }
            })
            .collect();
        n += per as u64;
        let frame = AudioFrame { data: data.into(), sample_rate: rate, num_channels: 1, samples_per_channel: per as u32 };
        let _ = source.capture_frame(&frame).await;
    }
}


/// The others' cameras, as they come in.
pub mod video {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use libwebrtc::video_frame::native::VideoFrameBufferExt;
    use libwebrtc::video_frame::{BoxVideoFrame, I420Buffer, VideoBuffer};

    /// Lines for the others' cameras in our offer.
    /// Nine, as Teams web: a grid of three by three.
    pub const SLOTS: usize = 9;
    /// Pictures handed on (to a screen): this many a second at most, a line,
    /// and no wider than this.
    const PICTURES_EVERY: Duration = Duration::from_millis(120);
    const PICTURE_WIDTH: u32 = 480;
    /// One tile among many: smaller and rarer, so nine cost about what four do.
    const CROWD_EVERY: Duration = Duration::from_millis(160);
    const CROWD_WIDTH: u32 = 360;
    /// A light call: every camera, and a screen, this rarely.
    const LIGHT_EVERY: Duration = Duration::from_millis(330);
    const LIGHT_SCREEN_EVERY: Duration = Duration::from_millis(500);
    /// The camera looked at: sharper.
    const LOOK_WIDTH: u32 = 960;

    /// Where pictures go, as small JPEGs: (line, or "me" for ours; the JPEG).
    pub type Sink = std::sync::Arc<dyn Fn(&str, &[u8]) + Send + Sync>;

    /// A sink, held back to its rate per line.
    pub struct Pictures {
        sink: Sink,
        last: Mutex<std::collections::HashMap<String, Instant>>,
        /// lines whose pictures are read, not glanced at (a shared screen):
        /// wider, less often
        big: Mutex<std::collections::HashSet<String>>,
        /// the others' cameras: how many come in, and the line looked at
        cameras: Mutex<(usize, Option<String>)>,
        light: std::sync::atomic::AtomicBool,
        /// how wide each line is shown (none told: as wide as `pace` says)
        sizes: Mutex<Option<std::collections::HashMap<String, u32>>>,
        screen_of: Mutex<Option<(String, String)>>,
        /// the shared screens' last pictures, whole
        kept: Mutex<std::collections::HashMap<String, I420Buffer>>,
    }

    impl Pictures {
        pub fn new(sink: Sink) -> Self {
            Pictures { sink, last: Mutex::new(Default::default()), big: Mutex::new(Default::default()), cameras: Mutex::new((0, None)), light: Default::default(), sizes: Default::default(), screen_of: Default::default(), kept: Default::default() }
        }

        pub fn light(&self, on: bool) {
            self.light.store(on, std::sync::atomic::Ordering::Relaxed);
        }

        /// How many cameras come in, and which line is the big one.
        pub fn cameras(&self, how_many: usize, look: Option<String>) {
            *self.cameras.lock().unwrap_or_else(|e| e.into_inner()) = (how_many, look);
        }

        /// How often, and how wide, a line's pictures go.
        pub(super) fn pace(&self, line: &str) -> (Duration, u32) {
            let light = self.light.load(std::sync::atomic::Ordering::Relaxed);
            if self.big.lock().unwrap_or_else(|e| e.into_inner()).contains(line) {
                return (if light { LIGHT_SCREEN_EVERY } else { Duration::from_millis(250) }, 1600);
            }
            let cameras = self.cameras.lock().unwrap_or_else(|e| e.into_inner());
            let (every, width) = match &*cameras {
                (_, Some(look)) if look == line => (PICTURES_EVERY, LOOK_WIDTH),
                (many, _) if *many > 4 => (CROWD_EVERY, CROWD_WIDTH),
                _ => (PICTURES_EVERY, PICTURE_WIDTH),
            };
            (if light { LIGHT_EVERY } else { every }, width)
        }

        /// Another of our screens may be about to come on "screen": the last
        /// one's picture goes.
        pub fn big(&self, line: &str) {
            self.kept.lock().unwrap_or_else(|e| e.into_inner()).remove(line);
            self.big.lock().unwrap_or_else(|e| e.into_inner()).insert(line.to_string());
        }

        /// Whose screen comes in (who, line), as it is now: another's, or
        /// none, and the last picture kept is gone.
        pub fn screen_of(&self, now: Option<&(String, String)>) {
            let mut had = self.screen_of.lock().unwrap_or_else(|e| e.into_inner());
            if had.as_ref() != now {
                *had = now.cloned();
                self.kept.lock().unwrap_or_else(|e| e.into_inner()).retain(|line, _| line == "screen");
            }
        }

        /// How wide each line is shown, by whoever shows the call: no wider
        /// is made, and nothing of a line not there (out of sight).
        pub fn sizes(self: &std::sync::Arc<Self>, sizes: std::collections::HashMap<String, u32>) {
            let mut had = self.sizes.lock().unwrap_or_else(|e| e.into_inner());
            // a screen nobody touches may send nothing for long: the picture
            // it had comes again, as big as it is shown now
            let grown: Vec<String> = match &*had {
                Some(had) => sizes.iter().filter(|(l, w)| had.get(*l).is_none_or(|h| h < *w)).map(|(l, _)| l.clone()).collect(),
                None => Vec::new(),
            };
            *had = Some(sizes);
            drop(had);
            let kept: Vec<_> = {
                let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
                grown.into_iter().filter_map(|l| kept.remove(&l).map(|b| (l, b))).collect()
            };
            if !kept.is_empty() {
                let me = self.clone();
                std::thread::spawn(move || kept.into_iter().for_each(|(line, buf)| me.make(&line, buf)));
            }
        }

        /// How wide a line's picture is made: 0, not at all.
        pub(super) fn width(&self, line: &str) -> u32 {
            let most = self.pace(line).1;
            match &*self.sizes.lock().unwrap_or_else(|e| e.into_inner()) {
                Some(sizes) => sizes.get(line).map_or(0, |w| most.min(*w)),
                None => most,
            }
        }

        /// A line's picture, had only if its turn has come.
        pub fn offer(&self, line: &str, buf: impl FnOnce() -> I420Buffer) {
            let every = self.pace(line).0;
            // out of sight, and not a screen (whose last one is kept)
            if self.width(line) == 0 && !self.is_big(line) {
                return;
            }
            {
                let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
                if last.get(line).is_some_and(|t| t.elapsed() < every) {
                    return;
                }
                last.insert(line.to_string(), Instant::now());
            }
            self.make(line, buf());
        }

        fn is_big(&self, line: &str) -> bool {
            self.big.lock().unwrap_or_else(|e| e.into_inner()).contains(line)
        }

        fn make(&self, line: &str, buf: I420Buffer) {
            let width = self.width(line);
            if self.is_big(line) {
                // the same picture, not a copy
                self.kept.lock().unwrap_or_else(|e| e.into_inner()).insert(line.to_string(), buf.to_i420());
            }
            if let Some(jpeg) = (width > 0).then(|| jpeg(&buf, width)).flatten() {
                (self.sink)(line, &jpeg);
            }
        }
    }

    /// A picture's planes, as the encoder takes them: they are already what a
    /// JPEG has inside, and going through RGB took four times as long.
    struct Planes<'a>(&'a I420Buffer);

    impl jpeg_encoder::ImageBuffer for Planes<'_> {
        fn get_jpeg_color_type(&self) -> jpeg_encoder::JpegColorType {
            jpeg_encoder::JpegColorType::Ycbcr
        }

        fn width(&self) -> u16 {
            self.0.width() as u16
        }

        fn height(&self) -> u16 {
            self.0.height() as u16
        }

        fn fill_buffers(&self, row: u16, to: &mut [Vec<u8>; 4]) {
            let (row, w) = (row as usize, self.0.width() as usize);
            let (sy, su, sv) = self.0.strides();
            let (y, u, v) = self.0.data();
            to[0].extend_from_slice(&y[row * sy as usize..][..w]);
            for (n, plane, stride) in [(1, u, su), (2, v, sv)] {
                let half = &plane[row / 2 * stride as usize..][..w.div_ceil(2)];
                to[n].extend(half.iter().flat_map(|&c| [c, c]).take(w));
            }
        }
    }

    /// A picture as JPEG, scaled down to `width` at most.
    pub fn jpeg(buf: &I420Buffer, width: u32) -> Option<Vec<u8>> {
        let (w0, h0) = (buf.width(), buf.height());
        if w0 < 2 || h0 < 2 || w0 > u16::MAX.into() || h0 > u16::MAX.into() {
            return None;
        }
        let small;
        let buf = if w0 > width {
            small = buf.scale(width as i32, ((h0 * width / w0) & !1).max(2) as i32);
            &small
        } else {
            buf
        };
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 70).encode_image(Planes(buf)).ok()?;
        Some(out)
    }
    /// How often the kept picture is written again.
    const SHOT_EVERY: Duration = Duration::from_secs(2);

    pub struct Received {
        frames: AtomicU64,
        pub tracks: AtomicU64,
        shot: Option<PathBuf>,
        last_shot: Mutex<Option<Instant>>,
        /// the lines whose pictures are read, and how many came on each
        lines: Mutex<std::collections::HashMap<String, u64>>,
        /// who reads each line
        readers: Mutex<std::collections::HashMap<String, tokio::task::AbortHandle>>,
        /// at the last look, by line: the stream on it, the pictures it had,
        /// and those that came out here (a 1:1)
        pub(super) looked: Mutex<std::collections::HashMap<String, (u32, u32, u64)>>,
        pub pictures: Option<std::sync::Arc<Pictures>>,
    }

    impl Received {
        pub fn new(shot: Option<PathBuf>, pictures: Option<std::sync::Arc<Pictures>>) -> Self {
            Received { frames: AtomicU64::new(0), tracks: AtomicU64::new(0), shot, last_shot: Mutex::new(None), lines: Default::default(), readers: Default::default(), looked: Default::default(), pictures }
        }

        pub(super) fn read_by(&self, mid: &str, reader: tokio::task::AbortHandle) {
            self.readers.lock().unwrap_or_else(|e| e.into_inner()).insert(mid.to_string(), reader);
        }

        /// Only these lines are still there: the others are no longer read.
        pub(super) fn keep(&self, live: &[String]) {
            self.lines.lock().unwrap_or_else(|e| e.into_inner()).retain(|mid, _| live.contains(mid));
            self.readers.lock().unwrap_or_else(|e| e.into_inner()).retain(|mid, reader| {
                let stays = live.contains(mid);
                if !stays {
                    reader.abort();
                }
                stays
            });
        }

        /// A line seen for the first time.
        pub(super) fn fresh(&self, mid: &str) -> bool {
            use std::collections::hash_map::Entry;
            match self.lines.lock().unwrap_or_else(|e| e.into_inner()).entry(mid.to_string()) {
                Entry::Occupied(_) => false,
                Entry::Vacant(e) => {
                    e.insert(0);
                    true
                }
            }
        }

        /// How many pictures came out on a line.
        pub(super) fn on(&self, mid: &str) -> u64 {
            self.lines.lock().unwrap_or_else(|e| e.into_inner()).get(mid).copied().unwrap_or(0)
        }

        pub fn count(&self) -> u64 {
            self.frames.load(Ordering::Relaxed)
        }

        pub fn frame(&self, mid: &str, frame: BoxVideoFrame) {
            self.frames.fetch_add(1, Ordering::Relaxed);
            if let Some(n) = self.lines.lock().unwrap_or_else(|e| e.into_inner()).get_mut(mid) {
                *n += 1;
            }
            if let Some(p) = &self.pictures {
                p.offer(mid, || frame.buffer.to_i420());
            }
            let Some(path) = &self.shot else { return };
            {
                let mut last = self.last_shot.lock().unwrap_or_else(|e| e.into_inner());
                if last.is_some_and(|t| t.elapsed() < SHOT_EVERY) {
                    return;
                }
                *last = Some(Instant::now());
            }
            let i420 = frame.buffer.to_i420();
            let (w, h) = (i420.width() as usize, i420.height() as usize);
            let (sy, su, sv) = i420.strides();
            let (y, u, v) = i420.data();
            let ppm = ppm(w, h, |x, r| {
                let yy = y[r * sy as usize + x] as f32;
                let uu = u[(r / 2) * su as usize + x / 2] as f32 - 128.0;
                let vv = v[(r / 2) * sv as usize + x / 2] as f32 - 128.0;
                [yy + 1.402 * vv, yy - 0.344 * uu - 0.714 * vv, yy + 1.772 * uu]
            });
            // one file per line, beside the asked one: <name>-<mid>.ppm
            let file = path.with_file_name(format!("{}-{mid}.ppm", path.file_stem().and_then(|s| s.to_str()).unwrap_or("video")));
            let _ = std::fs::write(file, ppm);
        }
    }

    /// A test picture that moves, at 15 a second: colour bars sliding
    /// sideways, a white square crossing, so a still or a frozen picture shows.
    pub async fn pattern(source: libwebrtc::video_source::native::NativeVideoSource, w: u32, h: u32, running: std::sync::Arc<std::sync::atomic::AtomicBool>, pictures: Option<std::sync::Arc<Pictures>>) {
        use libwebrtc::video_frame::{I420Buffer, VideoFrame, VideoRotation};
        let mut tick = tokio::time::interval(Duration::from_millis(66));
        let started = Instant::now();
        // BT.601 YUV of eight bars: white, yellow, cyan, green, magenta, red, blue, black
        const BARS: [(u8, u8, u8); 8] = [(235, 128, 128), (210, 16, 146), (170, 166, 16), (145, 54, 34), (106, 202, 222), (81, 90, 240), (41, 240, 110), (16, 128, 128)];
        let mut n: u64 = 0;
        while running.load(Ordering::Relaxed) {
            tick.tick().await;
            let mut buf = I420Buffer::new(w, h);
            let (sy, su, sv) = buf.strides();
            let (y, u, v) = buf.data_mut();
            let shift = (n * 4) as usize;
            let (bw, wu) = (w as usize, w as usize / 2);
            for r in 0..h as usize {
                for x in 0..bw {
                    let bar = BARS[((x + shift) * 8 / bw) % 8];
                    y[r * sy as usize + x] = bar.0;
                }
            }
            for r in 0..h as usize / 2 {
                for x in 0..wu {
                    let bar = BARS[((x * 2 + shift) * 8 / bw) % 8];
                    u[r * su as usize + x] = bar.1;
                    v[r * sv as usize + x] = bar.2;
                }
            }
            // the square: white, crossing once every four seconds
            let side = h as usize / 4;
            let at = ((n as usize * bw) / 60) % (bw - side);
            for r in (h as usize / 2 - side / 2)..(h as usize / 2 + side / 2) {
                for x in at..at + side {
                    y[r * sy as usize + x] = 235;
                    u[(r / 2) * su as usize + x / 2] = 128;
                    v[(r / 2) * sv as usize + x / 2] = 128;
                }
            }
            if let Some(p) = &pictures {
                p.offer("me", || buf.to_i420());
            }
            let frame = VideoFrame { rotation: VideoRotation::VideoRotation0, timestamp_us: started.elapsed().as_micros() as i64, frame_metadata: None, buffer: buf };
            source.capture_frame(&frame);
            n += 1;
        }
    }

    /// A picture as PPM: plain, and every viewer opens it.
    fn ppm(w: usize, h: usize, rgb: impl Fn(usize, usize) -> [f32; 3]) -> Vec<u8> {
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        out.reserve(w * h * 3);
        for r in 0..h {
            for x in 0..w {
                out.extend(rgb(x, r).map(|c| c.clamp(0.0, 255.0) as u8));
            }
        }
        out
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn many_cameras_come_smaller_and_the_one_looked_at_sharper() {
            let p = super::Pictures::new(std::sync::Arc::new(|_: &str, _: &[u8]| {}));
            p.big("11");
            p.cameras(3, None);
            assert_eq!(p.pace("2").1, super::PICTURE_WIDTH);
            p.cameras(9, Some("4".into()));
            assert_eq!(p.pace("2"), (super::CROWD_EVERY, super::CROWD_WIDTH));
            assert_eq!(p.pace("4").1, super::LOOK_WIDTH);
            assert_eq!(p.pace("11").1, 1600);
        }

        #[test]
        fn a_picture_is_as_wide_as_it_is_shown_and_none_is_made_out_of_sight() {
            use libwebrtc::video_frame::I420Buffer;
            let (tx, rx) = std::sync::mpsc::channel();
            let p = std::sync::Arc::new(super::Pictures::new(std::sync::Arc::new(move |line: &str, jpeg: &[u8]| {
                let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).unwrap();
                let _ = tx.send((line.to_string(), img.width(), img.height()));
            })));
            p.big("11");
            p.cameras(9, None);
            let sizes = |of: &[(&str, u32)]| p.sizes(of.iter().map(|(l, w)| (l.to_string(), *w)).collect());
            sizes(&[("2", 160), ("4", 900)]);
            for line in ["2", "3", "4", "11"] {
                p.offer(line, || I420Buffer::new_black(1280, 720));
            }
            assert_eq!(rx.try_iter().collect::<Vec<_>>(), [("2".into(), 160, 90), ("4".into(), super::CROWD_WIDTH, 202)]);
            // the screen comes in sight, then big, with nothing new from it
            let wait = std::time::Duration::from_secs(5);
            sizes(&[("11", 320)]);
            assert_eq!(rx.recv_timeout(wait).unwrap(), ("11".into(), 320, 180));
            sizes(&[("11", 1600)]);
            assert_eq!(rx.recv_timeout(wait).unwrap(), ("11".into(), 1280, 720));
            // someone else's screen on the same line: never the last one's picture
            p.screen_of(Some(&("8:orgid:b".into(), "11".into())));
            sizes(&[]);
            sizes(&[("11", 1600)]);
            assert!(rx.recv_timeout(std::time::Duration::from_millis(200)).is_err());
        }

        #[test]
        fn a_jpeg_has_the_pictures_colours() {
            let mut buf = libwebrtc::video_frame::I420Buffer::new(66, 34);
            let (y, u, v) = buf.data_mut();
            y.fill(120);
            u.fill(90);
            v.fill(200);
            let img = image::load_from_memory(&super::jpeg(&buf, 480).unwrap()).unwrap().to_rgb8();
            assert_eq!(img.dimensions(), (66, 34));
            for (got, want) in img.get_pixel(65, 33).0.into_iter().zip([221, 82, 53]) {
                assert!(got.abs_diff(want) <= 4, "{got} for {want}");
            }
        }

        #[test]
        fn a_ppm_has_its_header_and_three_bytes_a_pixel() {
            let p = super::ppm(2, 1, |x, _| if x == 0 { [300.0, 0.0, -5.0] } else { [1.0, 2.0, 3.0] });
            assert_eq!(&p[..11], b"P6\n2 1\n255\n");
            assert_eq!(&p[11..], &[255, 0, 0, 1, 2, 3]);
        }
    }
}
