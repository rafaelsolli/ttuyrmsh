//! Audio calls on Teams: signaling (rusty-teams' map), Teams' SDP dialect
//! and libwebrtc. The media stack only loads while a call runs.

mod error;
pub mod log;
pub mod camera;
mod candidates;
mod clip;
mod devices;
mod screen;
mod media;
mod people;
pub mod sdp;
pub mod signal;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use ttuyrmsh_teams::trouter::{self, Connection};

pub use devices::{Device, Devices, Share, Shareable};
pub use log::Log;
pub use media::video::Sink as PictureSink;
pub use media::{Counts, Source, VideoOut};
pub use signal::{Meeting, REACTIONS};
use signal::{CallbackLinks, Conversation, Participant, Relay, Renegotiation, Signaling, Target};

pub(crate) fn random_hex(bytes: usize) -> String {
    (0..bytes).map(|_| format!("{:02x}", rand::random::<u8>())).collect()
}

pub(crate) fn uuid() -> String {
    let h = random_hex(16);
    format!("{}-{}-4{}-a{}-{}", &h[0..8], &h[8..12], &h[13..16], &h[17..20], &h[20..32])
}

/// What a call tells whoever shows it.
#[derive(Debug, Clone)]
pub enum Update {
    /// a step of the setup, in words
    Step(String),
    /// once a second while connected
    Counts(Counts),
    /// the microphone, as it is now
    Muted(bool),
    /// who waits in the meeting's lobby (mri, name), when it changes
    Lobby(Vec<(String, String)>),
    /// our camera, as it is now
    Camera(bool),
    /// our screen shared, as it is now
    Screen(bool),
    /// who is in the call, when it or their cameras' lines change
    People(Vec<Person>),
    /// what there is to call with, when asked (Command::Devices)
    Devices(Devices),
    /// the call is heard here or not
    Sound(bool),
    /// our hand, as it is now
    Hand(bool),
    /// who speaks now (mris)
    Speaking(Vec<String>),
    /// someone's reaction ("me": ours), by its name in [`REACTIONS`]
    Reaction(String, String),
    /// a clip of ours in the camera's place, and one in the microphone's
    Playing { picture: bool, sound: bool },
    Ended(String),
}

/// The others' cameras, in a meeting: we take them; their pictures are
/// counted, and the last one of each line written beside `shot`
/// (`<stem>-<line>.ppm`) every two seconds, when given.
#[derive(Clone, Default)]
pub struct VideoIn {
    pub shot: Option<std::path::PathBuf>,
    /// and ours sent, from this
    pub send: Option<VideoOut>,
    /// from the start (else when asked: ToggleCamera)
    pub camera_on: bool,
    /// the pictures, small JPEGs, theirs by line and ours as "me" (a screen
    /// shows them; who is on which line comes in Update::People)
    pub pictures: Option<PictureSink>,
}

/// Someone in the call (not us), and the line their camera comes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub mri: String,
    pub name: String,
    /// their camera is on (its picture comes only on a line: [`CAMERAS`] at most)
    pub camera: bool,
    pub line: Option<String>,
    /// the line their shared screen comes on, while they share one
    pub screen: Option<String>,
    pub muted: bool,
    /// their hand is up: its place in the queue
    pub hand: Option<u64>,
    /// an organizer shows them to everyone
    pub spotlight: bool,
}

/// What whoever shows the call asks of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    ToggleMute,
    HangUp,
    /// let in everyone waiting in the lobby (as the organizer)
    AdmitLobby,
    /// take the call that rings here
    Answer,
    /// refuse it: it stops ringing everywhere
    Decline,
    /// our camera on or off (a call with video in, and a camera to send)
    ToggleCamera,
    /// our screen shared or not (the system's picker asks which)
    ToggleScreen,
    /// this of ours shared, in the place of what is
    Share(Share),
    /// tell what there is to call with
    Devices,
    /// another microphone, speaker or camera, by its [`Device::id`]
    Microphone(String),
    Speaker(String),
    Camera(String),
    /// whose camera is shown big (their mri), or nobody's: it comes sharper,
    /// and in a crowd it always has a line
    Look(Option<String>),
    /// fewer pictures a second, asked for and shown: less work for the computer
    Light(bool),
    /// how wide each line's pictures are shown, in points of the screen; those
    /// not named are out of sight, and none is made of them
    Sizes(std::collections::HashMap<String, u32>),
    /// hear the call or not; the others notice nothing
    ToggleSound,
    /// turn someone's microphone off (their mri)
    MutePerson(String),
    ToggleHand,
    /// one of [`REACTIONS`]
    React(String),
    /// this file in the camera's place for a while (a film with its sound,
    /// the .wav beside it); none: what is there goes
    Show(Option<std::path::PathBuf>),
    /// this one in the microphone's place
    Play(Option<std::path::PathBuf>),
}

/// The most cameras of others at once.
pub const CAMERAS: usize = media::video::SLOTS;

/// What a camera line was asked for: whose (its source), and how sharp.
type Asked = (u32, signal::Detail);

/// Which camera each line takes. A camera keeps its line while it is on (a
/// line changing hands blinks); the free ones go to the others, the one
/// looked at first. With more cameras than lines, some wait for one.
fn share_out(cameras: &std::collections::BTreeMap<String, u32>, look: Option<&str>, had: &[Option<Asked>]) -> Vec<Option<Asked>> {
    let looked = look.and_then(|m| cameras.get(m)).copied();
    let on = |src: u32| had.iter().flatten().any(|(s, _)| *s == src);
    let mut picked: Vec<u32> = looked.into_iter().collect();
    picked.extend(cameras.values().copied().filter(|s| Some(*s) != looked && on(*s)));
    picked.extend(cameras.values().copied().filter(|s| Some(*s) != looked && !on(*s)));
    picked.truncate(had.len());
    // one or two: all of them sharp
    let few = picked.len() <= 2;
    let asked = |src: u32| (src, if few || Some(src) == looked { signal::Detail::Big } else { signal::Detail::Small });
    let mut lines: Vec<Option<Asked>> = had.iter().map(|h| h.filter(|(s, _)| picked.contains(s)).map(|(s, _)| asked(s))).collect();
    let mut waiting = picked.into_iter().filter(|s| !on(*s));
    for line in lines.iter_mut().filter(|l| l.is_none()) {
        *line = waiting.next().map(asked);
    }
    lines
}

/// The camera that opens for `picked` (camera::open's rule), by its id.
fn camera_in_use(cameras: &[Device], picked: Option<&str>) -> String {
    cameras.iter().find(|c| Some(c.id.as_str()) == picked).or(cameras.first()).map(|c| c.id.clone()).unwrap_or_default()
}

/// The asks of a call while it runs.
pub type Commands = tokio::sync::mpsc::UnboundedReceiver<Command>;

/// Teams forgets a call leg nobody renews: how often, when it does not say.
const KEEP_ALIVE_SECONDS: u64 = 2700;
/// A broken connection gets this long to come back.
const BROKEN_FOR: Duration = Duration::from_secs(20);

/// Who we are, and the tokens a call needs.
pub struct Me {
    /// "8:orgid:<guid>"
    pub mri: String,
    pub display_name: String,
    pub skype_token: String,
    pub ic3_token: String,
    /// our 1:1 chat with the test bot ([`echo_thread_ids`]): Teams names it
    /// when it adds the bot
    pub echo_thread: Option<String>,
}

/// The ids our 1:1 chat with Teams' test bot can have: made from the two
/// ids, either way round.
pub fn echo_thread_ids(me_mri: &str) -> [String; 2] {
    let me = me_mri.rsplit(':').next().unwrap_or(me_mri);
    let bot = signal::ECHO_BOT_MRI.trim_start_matches("28:");
    [format!("19:{me}_{bot}@unq.gbl.spaces"), format!("19:{bot}_{me}@unq.gbl.spaces")]
}

/// A call's callback, split: `callAgent/<call>/<tag>/<scope>/<event>/`.
fn callback_event(path: &str) -> Option<(&str, &str)> {
    let mut parts = path.trim_end_matches('/').split('/').skip(3);
    Some((parts.next()?, parts.next()?))
}

/// What calls find on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Check {
    pub microphones: Vec<String>,
    pub speakers: Vec<String>,
    pub cameras: Vec<String>,
}

/// Starts the media stack and makes an offer with every line a meeting has,
/// then drops it: nothing is sent, nobody is called, no sign-in needed.
pub async fn check() -> Result<Check> {
    let relay = Relay { username: "check".into(), password: "check".into() };
    let mut media = media::Media::new(&relay, Source::Tone)?;
    media.receive_video(None, None);
    let sdp = media.offer().await?.signaled.sdp.clone();
    if !sdp.contains("m=audio") || !sdp.contains("m=video") {
        bail!("call: the media stack made an offer without sound or video");
    }
    let (microphones, speakers) = media.devices();
    let cameras = devices::cameras().into_iter().map(|(c, _)| c.name).collect();
    Ok(Check { microphones, speakers, cameras })
}

/// Teams' test call: the bot plays a greeting, records a few seconds of
/// us and plays them back. Hangs up after `length` or when `stop` fires.
pub async fn test_call(
    http: reqwest::Client,
    me: Me,
    source: Source,
    length: Duration,
    commands: Commands,
    log: Log,
    tell: impl Fn(Update),
) -> Result<()> {
    place(http, me, Goal::Bot, source, false, None, length, commands, log, tell).await
}

/// Joins a meeting's call. `muted`: we only listen; `video`: we take the
/// others' cameras too.
#[allow(clippy::too_many_arguments)]
pub async fn join_meeting(
    http: reqwest::Client,
    me: Me,
    meeting: &Meeting,
    source: Source,
    muted: bool,
    video: Option<VideoIn>,
    length: Duration,
    commands: Commands,
    log: Log,
    tell: impl Fn(Update),
) -> Result<()> {
    place(http, me, Goal::Meeting(meeting), source, muted, video, length, commands, log, tell).await
}

/// Calls someone (their MRI and name): it rings on their Teams. It starts
/// with sound; with `video`, each side's camera can be turned on after.
#[allow(clippy::too_many_arguments)]
pub async fn call_person(
    http: reqwest::Client,
    me: Me,
    who: &(String, String),
    source: Source,
    video: Option<VideoIn>,
    length: Duration,
    commands: Commands,
    log: Log,
    tell: impl Fn(Update),
) -> Result<()> {
    place(http, me, Goal::Person(who), source, false, video, length, commands, log, tell).await
}

/// How long a call rings here, if Teams never says it stopped.
const RING_FOR: Duration = Duration::from_secs(60);

/// Someone calls us (`payload`: what the push brought, `IncomingCall`'s):
/// takes hold of the call, so they hear it ring, and waits for
/// [`Command::Answer`] or [`Command::Decline`]. HangUp while it rings only
/// stops it here (this program closed): the user's other Teams ring on.
/// Answered, it goes on as any call; `video` as in [`call_person`].
#[allow(clippy::too_many_arguments)]
pub async fn ring(
    http: reqwest::Client,
    me: Me,
    payload: &Value,
    source: Source,
    video: Option<VideoIn>,
    length: Duration,
    mut commands: Commands,
    log: Log,
    tell: impl Fn(Update),
) -> Result<()> {
    let outcome = ring_and_talk(http, me, payload, source, video, length, &mut commands, &log, &tell).await;
    match &outcome {
        Ok(_) => log.line("ended"),
        Err(e) => log.why("ended by an error", &format!("{e:#}")),
    }
    tell(Update::Ended(match &outcome {
        Ok(why) => why.clone(),
        Err(e) => format!("{e:#}"),
    }));
    outcome.map(|_| ())
}

#[allow(clippy::too_many_arguments)]
async fn ring_and_talk(
    http: reqwest::Client,
    me: Me,
    payload: &Value,
    source: Source,
    video: Option<VideoIn>,
    length: Duration,
    commands: &mut Commands,
    log: &Log,
    tell: &impl Fn(Update),
) -> Result<String> {
    let call = signal::Notification::from_payload(payload).ok_or_else(|| anyhow!("call: this one can only be answered in Teams"))?;
    let epid = trouter::new_endpoint_id();
    let mut push = Connection::open(&http, &me.skype_token, &me.ic3_token, &epid).await.context("call: the push socket")?;
    let from = Participant { mri: me.mri.clone(), display_name: me.display_name.clone(), endpoint_id: epid, participant_id: call.participant_id() };
    let callbacks = CallbackLinks::new(&push.surl, &uuid());
    let signaling = Signaling::new(http.clone(), me.ic3_token.clone(), log.clone());
    let attached = signaling.attach(&call, &from, &callbacks).await?;
    if let Some(url) = attached.links.get("progress") {
        // they hear it ring; without it the call still can be taken
        let _ = signaling.post("ringing", url, Some(&signal::ringing_body(&from))).await;
    }
    tell(Update::Step("ringing".into()));
    let until = tokio::time::Instant::now() + RING_FOR;
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                // Enter in a terminal: the microphone's key, and there is none yet
                Some(Command::Answer | Command::ToggleMute) => break,
                Some(Command::Decline) => {
                    let leg = attached.links.get("callLeg").ok_or_else(|| anyhow!("call: Teams gave no way to decline it"))?;
                    signaling.end_leg(leg, true).await?;
                    return Ok("declined".into());
                }
                Some(Command::HangUp) | None => return Ok("hung up".into()),
                Some(_) => {}
            },
            () = tokio::time::sleep_until(until) => return Ok("no answer".into()),
            req = push.next_request() => {
                let req = req?;
                let ended = req.callback_path().filter(|p| p.contains(&callbacks.call_id)).and_then(callback_event).is_some_and(|e| matches!(e, ("call", "end") | ("conversation", "conversationEnd")));
                push.reply(&req, 200, "").await?;
                if ended {
                    let body: Value = serde_json::from_str(&req.text()?).unwrap_or(Value::Null);
                    log.body("<- it stopped ringing", &body);
                    return Ok(signal::end_words(&body));
                }
            }
        }
    }
    tell(Update::Step("answering".into()));
    let relay = Relay::fetch(&http, &me.ic3_token).await?;
    let mut media = media::Media::new(&relay, source)?;
    if let Some(v) = &video {
        media.receive_video(v.shot.clone(), v.pictures.clone());
    }
    log.sdp("their offer", &attached.offer);
    let sdp = media.take(&attached.offer, attached.from_mixer).await?;
    log.sdp("our answer", &sdp);
    let media_leg_id = uuid();
    let url = attached.links.get("acceptance").ok_or_else(|| anyhow!("call: Teams gave no way to answer it"))?;
    let accepted = signaling.post("answering", url, Some(&signal::accept_body(&from, &callbacks, &sdp, &media_leg_id))).await?;
    let mut links = attached.links;
    links.extend(signal::acknowledged_links(&accepted));
    let conversation = attached.conversation.unwrap_or_default();
    let polling = tokio::spawn(keep_polling(signaling.clone(), conversation.links.get("subscribe").cloned()));
    let who = (call.mri.clone(), call.name.clone());
    let mut live = Live { connected: true, leg: links.get("callLeg").cloned() };
    let outcome = run(&mut push, &signaling, &conversation, &from, &callbacks, &mut media, video.and_then(|v| v.send), OnAnswer::Talk { who: &who, taken: Some(&links) }, length, commands, log, &media_leg_id, tell, &mut live).await;
    polling.abort();
    leave(&signaling, &conversation, &from, &live, true).await;
    outcome
}

/// How far a call went, for leaving it.
#[derive(Default)]
struct Live {
    connected: bool,
    /// our leg of it
    leg: Option<String>,
}

/// Whatever happened, we leave the call: the conversation, and our leg of a
/// 1:1 (`person`). One nobody took yet stops ringing there.
async fn leave(signaling: &Signaling, conversation: &Conversation, from: &Participant, live: &Live, person: bool) {
    if let Ok(url) = conversation.link("leave") {
        let body = if person && !live.connected { signal::cancel_body(from) } else { signal::leave_body(from) };
        let _ = signaling.post("hanging up", url, Some(&body)).await;
    }
    if let (true, Some(leg)) = (person, &live.leg) {
        let _ = signaling.end_leg(leg, false).await;
    }
}

/// How long the other side of a 1:1 has to answer a camera's offer, and how
/// often one that crosses theirs is made again.
const CAMERA_ANSWER: Duration = Duration::from_secs(15);
const CAMERA_TRIES: u32 = 5;

/// A moment to wait before an offer that crossed theirs goes again: not the
/// same on both sides, or they would cross again.
fn after_a_clash() -> Instant {
    Instant::now() + Duration::from_millis(500 + u64::from(rand::random::<u32>() % 2000))
}

/// What a call we start is to.
#[derive(Clone, Copy)]
enum Goal<'a> {
    Bot,
    Meeting(&'a Meeting),
    /// their MRI and name
    Person(&'a (String, String)),
}

/// A call to the test bot, into a meeting, or to someone.
#[allow(clippy::too_many_arguments)]
async fn place(
    http: reqwest::Client,
    me: Me,
    goal: Goal<'_>,
    source: Source,
    muted: bool,
    video: Option<VideoIn>,
    length: Duration,
    mut commands: Commands,
    log: Log,
    tell: impl Fn(Update),
) -> Result<()> {
    let epid = trouter::new_endpoint_id();
    tell(Update::Step("connecting".into()));
    let mut push = Connection::open(&http, &me.skype_token, &me.ic3_token, &epid).await.context("call: the push socket")?;
    let relay = Relay::fetch(&http, &me.ic3_token).await?;
    let mut media = media::Media::new(&relay, source)?;
    // before the offer: not a word goes out of a muted microphone
    media.mute(muted);
    tell(Update::Muted(muted));
    if let Some(v) = &video {
        media.receive_video(v.shot.clone(), v.pictures.clone());
        if let (Some(out), true) = (&v.send, v.camera_on) {
            media.send_video(out.clone())?;
        }
    }
    let camera_out = video.as_ref().and_then(|v| v.send.clone());
    // a 1:1 says it carries a camera once one is on
    let takes_video = media.takes_video() && !matches!(goal, Goal::Person(_));
    let offer_sdp = match goal {
        Goal::Person(_) => media.offer_direct().await?,
        _ => media.offer().await?.signaled.sdp.clone(),
    };

    let from = Participant { mri: me.mri.clone(), display_name: me.display_name.clone(), endpoint_id: epid.clone(), participant_id: uuid() };
    let callbacks = CallbackLinks::new(&push.surl, &uuid());
    let signaling = Signaling::new(http.clone(), me.ic3_token.clone(), log.clone());
    let media_leg_id = uuid();
    log.sdp("our offer", &offer_sdp);
    let target = match goal {
        Goal::Bot => Target::Echo,
        Goal::Meeting(m) => Target::Meeting(m),
        Goal::Person(who) => Target::Person(who),
    };
    let body = signal::epconv_body(&from, &callbacks, &target, &offer_sdp, &media_leg_id, takes_video);
    let conversation = match goal {
        Goal::Bot => {
            tell(Update::Step("calling the test bot".into()));
            signaling.create(&body).await?
        }
        Goal::Person(_) => {
            tell(Update::Step("calling".into()));
            signaling.create(&body).await?
        }
        Goal::Meeting(m) => {
            tell(Update::Step("joining the meeting".into()));
            let subscribed = signaling.create(&signal::subscribe_body(&from, &callbacks, m)).await?;
            signaling.join(subscribed, &body).await?
        }
    };

    let polling = tokio::spawn(keep_polling(signaling.clone(), conversation.links.get("subscribe").cloned()));
    let on_answer = match goal {
        Goal::Bot => OnAnswer::AddBot(me.echo_thread.as_deref()),
        Goal::Meeting(_) => OnAnswer::SayMuted(muted),
        Goal::Person(who) => OnAnswer::Talk { who, taken: None },
    };
    let mut live = Live::default();
    let outcome = run(&mut push, &signaling, &conversation, &from, &callbacks, &mut media, camera_out, on_answer, length, &mut commands, &log, &media_leg_id, &tell, &mut live).await;
    polling.abort();
    leave(&signaling, &conversation, &from, &live, matches!(goal, Goal::Person(_))).await;
    drop(media);
    let why = match &outcome {
        Ok(why) => why.clone(),
        Err(e) => format!("{e:#}"),
    };
    // an error's text may carry what Teams answered: the log leaves that out
    match &outcome {
        Ok(_) => log.line("ended"),
        Err(e) => log.why("ended by an error", &format!("{e:#}")),
    }
    tell(Update::Ended(why));
    outcome.map(|_| ())
}

/// Keeps the conversation's long poll open while the call runs.
async fn keep_polling(signaling: Signaling, first: Option<String>) {
    let Some(mut url) = first else { return };
    loop {
        match signaling.poll(&url).await {
            Ok(Some(next)) => url = next,
            Ok(None) => tokio::time::sleep(Duration::from_millis(500)).await,
            Err(_) => tokio::time::sleep(Duration::from_secs(3)).await,
        }
    }
}

/// What we do once Teams answers.
#[derive(Clone, Copy)]
enum OnAnswer<'a> {
    /// the test call: bring the bot in (our chat with it)
    AddBot(Option<&'a str>),
    /// a meeting: show the others our microphone's state
    SayMuted(bool),
    /// a 1:1 call, with them; `taken`: they called and we answered, so it is
    /// up already, and these are its links
    Talk { who: &'a (String, String), taken: Option<&'a std::collections::BTreeMap<String, String>> },
}

/// Where Teams' callbacks come from: the push socket (a made-up one in tests).
trait Callbacks {
    fn next_request(&mut self) -> impl std::future::Future<Output = Result<trouter::Request>> + Send;
    fn reply(&mut self, to: &trouter::Request, status: u16, body: &str) -> impl std::future::Future<Output = Result<()>> + Send;
}

impl Callbacks for Connection {
    async fn next_request(&mut self) -> Result<trouter::Request> {
        Connection::next_request(self).await
    }

    async fn reply(&mut self, to: &trouter::Request, status: u16, body: &str) -> Result<()> {
        Connection::reply(self, to, status, body).await
    }
}

#[allow(clippy::too_many_arguments)]
async fn run(
    push: &mut impl Callbacks,
    signaling: &Signaling,
    conversation: &Conversation,
    from: &Participant,
    callbacks: &CallbackLinks,
    media: &mut media::Media,
    mut camera_out: Option<VideoOut>,
    on_answer: OnAnswer<'_>,
    length: Duration,
    commands: &mut Commands,
    log: &Log,
    media_leg_id: &str,
    tell: &impl Fn(Update),
    live: &mut Live,
) -> Result<String> {
    let started = Instant::now();
    let mut connected_at: Option<Instant> = None;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (failed_tx, mut failed) = tokio::sync::mpsc::channel::<String>(1);
    let person = match on_answer {
        OnAnswer::Talk { who, .. } => Some(who),
        _ => None,
    };
    // someone needs time to pick up (Teams itself gives up first)
    let answer_by = Duration::from_secs(if person.is_some() { 90 } else { 40 });
    let mut muted = matches!(on_answer, OnAnswer::SayMuted(true));
    let in_meeting = matches!(on_answer, OnAnswer::SayMuted(_));
    // endpoint state messages are numbered; the first two went with the join
    let mut said = 2;
    let say_muted = |muted: bool, said: &mut u32| {
        *said += 1;
        // only what the others see: the microphone itself is already as asked
        if let Ok(url) = conversation.link("updateEndpointState").map(str::to_string) {
            let (signaling, body) = (signaling.clone(), signal::muted_body(from, muted, *said));
            tokio::spawn(async move {
                let _ = signaling.post("saying the microphone's state", &url, Some(&body)).await;
            });
        }
    };
    let mut keep_alive: Option<(String, Duration, Instant)> = None;
    // the lobby: mri → name, as the roster says
    let mut lobby: std::collections::BTreeMap<String, String> = Default::default();
    let mut broken: Option<Instant> = None;
    let mut mic_opened = false;
    let mut ticks: u64 = 0;
    // the others' cameras: who sends one (mri → source), our lines for
    // them (mid, stream id), what each line was asked for, and where to ask
    let mut cameras: std::collections::BTreeMap<String, u32> = Default::default();
    let mut slots: Vec<(String, u32)> = Vec::new();
    let mut asked: Vec<Option<Asked>> = Vec::new();
    let mut ask_at: Option<String> = None;
    let mut asks: u64 = 0;
    let mut look: Option<String> = None;
    // a light call; and it changed: the lines are asked for again
    let light = AtomicBool::new(false);
    let (again, share_again) = (AtomicBool::new(false), AtomicBool::new(false));
    let pictures = media.pictures();
    let mut ask_cameras = |cameras: &std::collections::BTreeMap<String, u32>, slots: &[(String, u32)], look: Option<&str>, asked: &mut Vec<Option<Asked>>, ask_at: &Option<String>| {
        let Some(url) = ask_at else { return };
        asked.resize(slots.len(), None);
        let wants = share_out(cameras, look, asked);
        if let Some(p) = &pictures {
            let looked = look.and_then(|m| cameras.get(m));
            let line = slots.iter().zip(&wants).find(|(_, w)| w.is_some_and(|(s, _)| Some(&s) == looked)).map(|((mid, _), _)| mid.clone());
            p.cameras(wants.iter().flatten().count(), line);
        }
        let again = again.swap(false, Ordering::Relaxed);
        for (((mid, stream), had), want) in slots.iter().zip(asked.iter_mut()).zip(wants) {
            if want == *had && !(again && want.is_some()) {
                continue;
            }
            *had = want;
            asks += 1;
            log.line(&format!("video: line {mid} {}", if want.is_some() { "asks for a camera" } else { "asks for none" }));
            let (signaling, url, body) = (signaling.clone(), url.clone(), signal::video_request_body(mid, *stream, want.map(|(s, _)| s), asks, want.map_or(signal::Detail::Small, |(_, d)| d), light.load(Ordering::Relaxed)));
            tokio::spawn(async move {
                let _ = signaling.post("asking for a camera", &url, Some(&body)).await;
            });
        }
    };
    // our camera's line and where to say it is on: from the answer
    let mut camera_at: Option<(String, String)> = None;
    // where line changes are told (updateMediaDescriptions), from the answer
    let mut desc_at: Option<String> = None;
    let (screen_tx, mut screen_rx) = tokio::sync::mpsc::unbounded_channel::<(u32, Result<()>)>();
    // which picker is the last one opened: an older one's answer is late
    let mut picks: u32 = 0;
    let (devices_tx, mut devices_rx) = tokio::sync::mpsc::unbounded_channel::<Devices>();
    let say_screen = |on: bool, media: &media::Media, desc_at: &Option<String>, asks: &mut u32| {
        let (Some(url), Some(mid)) = (desc_at.clone(), media.share_mid()) else { return };
        *asks += 1;
        let (signaling, body) = (signaling.clone(), signal::screen_body(&mid, on, *asks));
        log.line(&format!("video: our screen {} on line {mid}", if on { "on" } else { "off" }));
        tokio::spawn(async move {
            let _ = signaling.post("our screen", &url, Some(&body)).await;
        });
    };
    let mut camera_asks: u32 = 0;
    // everyone's shared screens, ours too
    let mut all_shares = std::collections::BTreeMap::new();
    let say_camera = |on: bool, media: &media::Media, camera_at: &Option<(String, String)>, ask_at: &Option<String>, asks: &mut u32| {
        // a 1:1 makes a new offer instead (at the top of the loop, below)
        if media.direct() {
            return;
        }
        let Some((mid, url)) = camera_at else { return };
        *asks += 1;
        let posts = [
            Some(("our camera", url.clone(), signal::camera_body(mid, on, *asks))),
            ask_at.as_ref().filter(|_| on).map(|at| {
                let (w, h) = media.camera_size();
                ("what our camera sends", at.clone(), signal::send_capabilities_body(mid, w, h, *asks as u64))
            }),
        ];
        log.line(&format!("video: our camera {} on line {mid}", if on { "on" } else { "off" }));
        let signaling = signaling.clone();
        tokio::spawn(async move {
            for (what, url, body) in posts.into_iter().flatten() {
                let _ = signaling.post(what, &url, Some(&body)).await;
            }
        });
    };
    // a 1:1's camera: where a new offer goes; the one under way (since when,
    // and with our picture or not); when the next may go, and how many
    // crossed theirs
    let mut offer_at: Option<String> = match on_answer {
        OnAnswer::Talk { taken: Some(links), .. } => links.get("mediaRenegotiation").cloned(),
        _ => None,
    };
    let mut offered: Option<(Instant, bool)> = None;
    let mut offer_after = Instant::now();
    let mut clashes: u32 = 0;
    let (refused_tx, mut refused_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    // their camera's line, while it is on (a 1:1's: no roster tells)
    let their_line: std::sync::Mutex<Option<String>> = Default::default();
    // and the one their screen comes on, while they share it
    let their_screen: std::sync::Mutex<Option<String>> = Default::default();
    // clips of ours: each one's number, so an old one's end stops no new one
    let (clip_tx, mut clip_rx) = tokio::sync::mpsc::unbounded_channel::<u32>();
    let (mut clips, mut shown, mut played): (u32, u32, u32) = (0, 0, 0);
    // the sound that plays is the film's
    let mut film_sound = false;
    macro_rules! tell_playing {
        () => {
            tell(Update::Playing { picture: media.showing(), sound: media.playing() })
        };
    }
    macro_rules! stop_play {
        () => {
            if media.stop_play() {
                log.line("our sound ended");
                film_sound = false;
                if muted {
                    say_muted(true, &mut said);
                }
                tell_playing!();
            }
        };
    }
    macro_rules! stop_show {
        () => {
            if media.stop_show() {
                log.line("our clip ended");
                // off, or its size again
                say_camera(media.sends_video(), &media, &camera_at, &ask_at, &mut camera_asks);
                if film_sound {
                    stop_play!();
                }
                tell_playing!();
            }
        };
    }
    macro_rules! play {
        ($path:expr) => {{
            clips += 1;
            let (n, done) = (clips, clip_tx.clone());
            let on = media.playing();
            match media.play($path, Box::new(move || { let _ = done.send(n); })) {
                Ok(()) => {
                    played = n;
                    log.line("a sound of ours plays");
                    if muted && !on {
                        say_muted(false, &mut said);
                    }
                    true
                }
                Err(e) => {
                    tell(Update::Step(format!("the clip: {e:#}")));
                    false
                }
            }
        }};
    }
    // who was there as we came in
    if roster_lobby(&conversation.roster, &mut lobby) {
        tell(Update::Lobby(lobby.clone().into_iter().collect()));
    }
    // shared screens: who shares (mri → source), the line for them, and
    // whose we asked for on it
    let mut shares: std::collections::BTreeMap<String, u32> = Default::default();
    let mut share_slot: Option<(String, u32)> = None;
    let mut share_asked: Option<u32> = None;
    let share_shown = |shares: &std::collections::BTreeMap<String, u32>, slot: &Option<(String, u32)>, asked: &Option<u32>| -> Option<(String, String)> {
        let direct = person.and_then(|who| Some((who.0.clone(), their_screen.lock().unwrap_or_else(|e| e.into_inner()).clone()?)));
        let shown = direct.or_else(|| slot.as_ref().zip(*asked).and_then(|((mid, _), src)| shares.iter().find(|(_, s)| **s == src).map(|(m, _)| (m.clone(), mid.clone()))));
        if let Some(p) = &pictures {
            p.screen_of(shown.as_ref());
        }
        shown
    };
    let mut share_asks: u64 = 1_000_000;
    let mut ask_share = |shares: &std::collections::BTreeMap<String, u32>, slot: &Option<(String, u32)>, asked: &mut Option<u32>, ask_at: &Option<String>| {
        let (Some(url), Some((mid, stream))) = (ask_at, slot) else { return };
        let want = shares.values().next().copied();
        let again = share_again.swap(false, Ordering::Relaxed);
        if want == *asked && !(again && want.is_some()) {
            return;
        }
        *asked = want;
        share_asks += 1;
        log.line(&format!("video: line {mid} {}", if want.is_some() { "asks for the shared screen" } else { "asks for no screen" }));
        let (signaling, url, body) = (signaling.clone(), url.clone(), signal::video_request_body(mid, *stream, want, share_asks, signal::Detail::Screen, light.load(Ordering::Relaxed)));
        tokio::spawn(async move {
            let _ = signaling.post("asking for the shared screen", &url, Some(&body)).await;
        });
    };
    let mut people: std::collections::BTreeMap<String, String> = Default::default();
    let mut told: Vec<Person> = Vec::new();
    let tell_people = |people: &std::collections::BTreeMap<String, String>, seats: &people::Seats, cameras: &std::collections::BTreeMap<String, u32>, slots: &[(String, u32)], asked: &[Option<Asked>], told: &mut Vec<Person>, shown: &Option<(String, String)>| {
        let now: Vec<Person> = people
            .iter()
            .map(|(mri, name)| {
                let direct = person.filter(|who| who.0 == *mri).and_then(|_| their_line.lock().unwrap_or_else(|e| e.into_inner()).clone());
                let line = direct.or_else(|| cameras.get(mri).and_then(|src| slots.iter().zip(asked).find(|(_, a)| a.is_some_and(|(s, _)| s == *src)).map(|((mid, _), _)| mid.clone())));
                let screen = shown.as_ref().filter(|(who, _)| who == mri).map(|(_, mid)| mid.clone());
                let seat = seats.get(mri).cloned().unwrap_or_default();
                Person { mri: mri.clone(), name: name.clone(), camera: line.is_some() || cameras.contains_key(mri), line, screen, muted: seat.muted, hand: seat.hand.map(|h| h.rank), spotlight: seat.spotlight }
            })
            .collect();
        if now != *told {
            *told = now.clone();
            tell(Update::People(now));
        }
    };
    roster_people(&conversation.roster, &from.mri, &mut people);
    let mut seats = people::Seats::default();
    people::take(&mut seats, &conversation.roster);
    let mut speaking = people::Speaking::default();
    let mut voices = tokio::time::interval(Duration::from_millis(250));
    voices.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut silent = false;
    // our hand's state, while it is up
    let mut hand: Option<String> = None;
    let mut states: u32 = 0;
    roster_sources(&conversation.roster, &from.mri, &mut shares, true);
    if roster_cameras(&conversation.roster, &from.mri, &mut cameras) {
        log.line(&format!("video: {} camera(s) on as we came in", cameras.len()));
    }
    if let OnAnswer::Talk { who, taken: Some(links) } = on_answer {
        keep_alive = links.get("callLeg").map(|url| (url.clone(), Duration::from_secs(KEEP_ALIVE_SECONDS * 9 / 10), Instant::now()));
        connected_at = Some(Instant::now());
        tell(Update::Step("in the call".into()));
        people.entry(who.0.clone()).or_insert_with(|| who.1.clone());
        tell_people(&people, &seats, &cameras, &slots, &asked, &mut told, &None);
    }
    macro_rules! see_their_pictures {
        () => {{
            let line = media.their_camera();
            let new = {
                let mut had = their_line.lock().unwrap_or_else(|e| e.into_inner());
                let new = *had != line;
                *had = line.clone();
                new
            };
            if new {
                log.line(if line.is_some() { "video: their camera is on" } else { "video: their camera is off" });
            }
            let screen = media.their_screen();
            let new_screen = {
                let mut had = their_screen.lock().unwrap_or_else(|e| e.into_inner());
                let new = *had != screen;
                *had = screen.clone();
                new
            };
            if new_screen {
                log.line(if screen.is_some() { "video: they share their screen" } else { "video: they no longer share their screen" });
                if let (Some(line), Some(p)) = (&screen, media.pictures()) {
                    p.big(line);
                }
            }
            if new || new_screen {
                let shown = share_shown(&shares, &share_slot, &share_asked);
                tell_people(&people, &seats, &cameras, &slots, &asked, &mut told, &shown);
            }
            if let (true, Some(p)) = (media.direct(), media.pictures()) {
                p.cameras(usize::from(line.is_some()), line.filter(|_| look.is_some()));
            }
        }};
    }
    // our picture did not get through: nothing is left half on
    macro_rules! no_camera {
        ($why:expr) => {{
            offered = None;
            clashes = 0;
            log.why("video: our camera's offer came to nothing", &$why.to_string());
            stop_show!();
            if media.sends_video() {
                media.stop_video();
                tell(Update::Camera(false));
            }
            tell(Update::Step(format!("the camera: {}", $why)));
        }};
    }
    see_their_pictures!();
    loop {
        // a 1:1: what goes out of our camera, and what both sides agreed on
        if media.direct() && media.takes_video() && connected_at.is_some() {
            if offered.is_some_and(|(since, _)| since.elapsed() > CAMERA_ANSWER) {
                media.take_back().await;
                no_camera!("the other side did not answer");
            }
            let on = media.picture_wanted();
            if offered.is_none() && on != media.picture_agreed() && Instant::now() >= offer_after {
                match (offer_at.clone(), media.offer_again().await) {
                    (Some(url), Ok(sdp)) => {
                        log.sdp(if on { "our offer, with our camera" } else { "our offer, without our camera" }, &sdp);
                        offered = Some((Instant::now(), on));
                        let (signaling, refused) = (signaling.clone(), refused_tx.clone());
                        let body = signal::renegotiation_body(from, callbacks, &sdp, media_leg_id, on, media.their_screen().is_some());
                        tokio::spawn(async move {
                            if let Err(e) = signaling.post("offering our camera", &url, Some(&body)).await {
                                let _ = refused.send(format!("{e:#}"));
                            }
                        });
                    }
                    (None, _) => {
                        media.take_back().await;
                        offer_after = Instant::now() + CAMERA_ANSWER;
                        if on {
                            no_camera!("this call can't take it");
                        }
                    }
                    (_, Err(e)) => {
                        offer_after = Instant::now() + CAMERA_ANSWER;
                        if on {
                            no_camera!(format!("{e:#}"));
                        }
                    }
                }
            }
        }
        if connected_at.is_some_and(|t| t.elapsed() > length) {
            return Ok("done".into());
        }
        if person.is_some() && connected_at.is_none() && started.elapsed() > answer_by {
            return Ok("no answer".into());
        }
        if connected_at.is_none() && started.elapsed() > answer_by {
            bail!("call: Teams did not answer");
        }
        tokio::select! {
            Some(command) = commands.recv() => match command {
                Command::HangUp => return Ok("hung up".into()),
                // it no longer rings
                Command::Answer | Command::Decline => {}
                Command::AdmitLobby => {
                    if lobby.is_empty() {
                        tell(Update::Step("nobody waits in the lobby".into()));
                    }
                    // one by one, as Teams web: its admitAll leaves anonymous guests waiting
                    for (mri, name) in lobby.clone() {
                        let Ok(url) = conversation.link("admit").map(str::to_string) else {
                            tell(Update::Step("this call cannot let anyone in".into()));
                            break;
                        };
                        let body = signal::admit_body(from, &mri, &name, callbacks);
                        match signaling.post("letting someone in", &url, Some(&body)).await {
                            Ok(_) => tell(Update::Step(format!("letting {} in", if name.is_empty() { "a guest" } else { name.as_str() }))),
                            Err(e) => tell(Update::Step(format!("could not let them in: {e:#}"))),
                        }
                    }
                }
                Command::ToggleScreen if media.screen_busy() => {
                    media.stop_screen();
                    log.line("screen no longer shared");
                    tell(Update::Screen(false));
                    say_screen(false, &media, &desc_at, &mut camera_asks);
                }
                Command::ToggleScreen | Command::Share(_) => {
                    let what = if let Command::Share(what) = command { what } else { Share::Screen(None) };
                    let Some((source, running, ended, pictures)) = media.prepare_screen() else {
                        tell(Update::Step("the screen: this call cannot share one".into()));
                        continue;
                    };
                    tell(Update::Step("choosing a screen".into()));
                    picks += 1;
                    let (chosen, pick) = (screen_tx.clone(), picks);
                    tokio::task::spawn_blocking(move || {
                        let _ = chosen.send((pick, screen::start(what, source, running, ended, pictures)));
                    });
                }
                Command::Devices => {
                    let (found, camera) = (devices_tx.clone(), camera_out.clone());
                    // cameras and windows can take a moment to list
                    tokio::task::spawn_blocking(move || {
                        let mut d = Devices::default();
                        if let Some(VideoOut::Camera(picked)) = camera {
                            d.cameras = devices::cameras().into_iter().map(|(c, _)| c).collect();
                            d.camera = camera_in_use(&d.cameras, picked.as_deref());
                            (d.picker, d.screens, d.windows) = devices::shareable();
                        }
                        let _ = found.send(d);
                    });
                }
                Command::Microphone(id) => match media.pick_microphone(&id) {
                    Ok(there) => log.line(if there { "another microphone picked" } else { "the microphone picked is not here" }),
                    Err(e) => tell(Update::Step(format!("the microphone: {e:#}"))),
                },
                Command::Speaker(id) => match media.pick_speaker(&id) {
                    Ok(there) => log.line(if there { "another speaker picked" } else { "the speaker picked is not here" }),
                    Err(e) => tell(Update::Step(format!("the speaker: {e:#}"))),
                },
                Command::Camera(id) => {
                    let Some(VideoOut::Camera(had)) = camera_out.clone() else { continue };
                    stop_show!();
                    let cameras: Vec<Device> = devices::cameras().into_iter().map(|(c, _)| c).collect();
                    if !cameras.iter().any(|c| c.id == id) {
                        log.line("the camera picked is not here");
                        continue;
                    }
                    let same = camera_in_use(&cameras, had.as_deref()) == id;
                    camera_out = Some(VideoOut::Camera(Some(id.clone())));
                    if same || !media.sends_video() {
                        continue;
                    }
                    let size = media.camera_size();
                    media.stop_video();
                    if let Err(e) = media.send_video(VideoOut::Camera(Some(id))) {
                        tell(Update::Step(format!("the camera: {e:#}")));
                        // back to the one that worked
                        camera_out = Some(VideoOut::Camera(had.clone()));
                        if media.send_video(VideoOut::Camera(had)).is_err() {
                            tell(Update::Camera(false));
                            say_camera(false, &media, &camera_at, &ask_at, &mut camera_asks);
                            continue;
                        }
                    }
                    log.line("another camera picked");
                    if media.camera_size() != size {
                        say_camera(true, &media, &camera_at, &ask_at, &mut camera_asks);
                    }
                }
                Command::ToggleCamera => {
                    let Some(out) = &camera_out else {
                        tell(Update::Step("no camera in this call".into()));
                        continue;
                    };
                    stop_show!();
                    let on = !media.sends_video();
                    let done: Result<()> = if on { media.send_video(out.clone()) } else { media.stop_video(); Ok(()) };
                    match done {
                        Ok(()) => {
                            log.line(if on { "camera on" } else { "camera off" });
                            tell(Update::Camera(on));
                            say_camera(on, &media, &camera_at, &ask_at, &mut camera_asks);
                        }
                        Err(e) => tell(Update::Step(format!("the camera: {e:#}"))),
                    }
                }
                Command::Look(who) => {
                    look = who;
                    see_their_pictures!();
                    if !media.direct() {
                        ask_cameras(&cameras, &slots, look.as_deref(), &mut asked, &ask_at);
                    }
                    let shown = share_shown(&shares, &share_slot, &share_asked);
                    tell_people(&people, &seats, &cameras, &slots, &asked, &mut told, &shown);
                }
                Command::Sizes(sizes) => {
                    if let Some(p) = &pictures {
                        p.sizes(sizes);
                    }
                }
                Command::Light(on) => {
                    if light.swap(on, Ordering::Relaxed) != on {
                        log.line(if on { "a light call: fewer pictures" } else { "no longer a light call" });
                        if let Some(p) = &pictures {
                            p.light(on);
                        }
                        // in a 1:1 how many come is the other side's to say
                        if !media.direct() {
                            again.store(true, Ordering::Relaxed);
                            share_again.store(true, Ordering::Relaxed);
                            ask_cameras(&cameras, &slots, look.as_deref(), &mut asked, &ask_at);
                            ask_share(&shares, &share_slot, &mut share_asked, &ask_at);
                        }
                    }
                }
                Command::ToggleSound => {
                    silent = !silent;
                    media.silence(silent);
                    log.line(if silent { "the call's sound off" } else { "the call's sound on" });
                    tell(Update::Sound(!silent));
                }
                Command::MutePerson(mri) => {
                    let done = match conversation.link("mute").map(str::to_string) {
                        Ok(url) => signaling.post("turning someone's microphone off", &url, Some(&signal::mute_person_body(from, &mri))).await,
                        Err(e) => Err(e),
                    };
                    if let Err(e) = done {
                        tell(Update::Step(format!("could not mute them: {e:#}")));
                    }
                }
                Command::ToggleHand => {
                    states += 1;
                    let done = match &hand {
                        None => match conversation.link("publishState").map(str::to_string) {
                            Ok(url) => signaling.post("our hand up", &url, Some(&signal::hand_up_body(from, states))).await.map(|v| signal::hand_id(&v)),
                            Err(e) => Err(e),
                        },
                        Some(id) => match conversation.link("removeState").map(str::to_string) {
                            Ok(url) => signaling.post("our hand down", &url, Some(&signal::hand_down_body(from, states, id))).await.map(|_| None),
                            Err(e) => Err(e),
                        },
                    };
                    match done {
                        Ok(now) => {
                            hand = now;
                            tell(Update::Hand(hand.is_some()));
                        }
                        Err(e) => tell(Update::Step(format!("the hand: {e:#}"))),
                    }
                }
                Command::React(name) => {
                    if !REACTIONS.contains(&name.as_str()) {
                        continue;
                    }
                    let done = match conversation.link("sendMessage").map(str::to_string) {
                        Ok(url) => signaling.post("a reaction", &url, Some(&signal::reaction_body(from, &name))).await,
                        Err(e) => Err(e),
                    };
                    match done {
                        Ok(_) => tell(Update::Reaction("me".into(), name)),
                        Err(e) => tell(Update::Step(format!("the reaction: {e:#}"))),
                    }
                }
                Command::Show(None) => stop_show!(),
                Command::Play(None) => stop_play!(),
                Command::Show(_) | Command::Play(_) if connected_at.is_none() => tell(Update::Step("the clip: the call isn't up yet".into())),
                Command::Show(Some(path)) => {
                    clips += 1;
                    let (n, done) = (clips, clip_tx.clone());
                    match media.show(&path, Box::new(move || { let _ = done.send(n); })) {
                        Ok(()) => {
                            shown = n;
                            log.line("a clip of ours in the camera's place");
                            say_camera(true, &media, &camera_at, &ask_at, &mut camera_asks);
                            if film_sound {
                                stop_play!();
                            }
                            let sound = path.with_extension("wav");
                            if sound.is_file() {
                                film_sound = play!(&sound);
                            }
                            tell_playing!();
                        }
                        Err(e) => tell(Update::Step(format!("the clip: {e:#}"))),
                    }
                }
                Command::Play(Some(path)) => {
                    if play!(&path) {
                        film_sound = false;
                    }
                    tell_playing!();
                }
                // over a sound of ours it stops that: a muted microphone doesn't open
                Command::ToggleMute if media.playing() && muted => stop_play!(),
                Command::ToggleMute => {
                    // first: the microphone comes back already so
                    media.mute(!muted);
                    stop_play!();
                    muted = !muted;
                    media.mute(muted);
                    log.line(if muted { "microphone off" } else { "microphone on" });
                    tell(Update::Muted(muted));
                    if connected_at.is_some() {
                        say_muted(muted, &mut said);
                    }
                }
            },
            Some(why) = failed.recv() => bail!(why),
            Some(why) = refused_rx.recv() => if offered.is_some() {
                media.take_back().await;
                offer_after = Instant::now() + Duration::from_secs(2);
                no_camera!(why);
            },
            Some(n) = clip_rx.recv() => {
                if n == shown {
                    stop_show!();
                } else if n == played {
                    stop_play!();
                }
            }
            Some(mut d) = devices_rx.recv() => {
                media.sound_devices(&mut d);
                tell(Update::Devices(d));
            }
            Some((pick, chosen)) = screen_rx.recv() => {
                // the picker answered (a stop, or a newer one, meanwhile already cleared it)
                if !media.picking() || pick != picks {
                    continue;
                }
                let shared = media.sharing();
                match chosen.and_then(|()| media.attach_screen()) {
                    Ok(()) => {
                        log.line("screen shared");
                        tell(Update::Screen(true));
                        if !shared {
                            say_screen(true, &media, &desc_at, &mut camera_asks);
                        }
                    }
                    Err(e) => {
                        // what was shared before goes on
                        media.stop_picking();
                        tell(Update::Screen(shared));
                        tell(Update::Step(format!("the screen: {e:#}")));
                    }
                }
            }
            _ = voices.tick(), if connected_at.is_some() => {
                let (heard, alone) = media.voices();
                let who: Vec<String> = if alone {
                    people.keys().take(if people.len() == 1 { 1 } else { 0 }).cloned().collect()
                } else {
                    seats.iter().filter(|(m, s)| people.contains_key(*m) && !s.muted && s.voices.iter().any(|v| heard.contains(v))).map(|(m, _)| m.clone()).collect()
                };
                if let Some(who) = speaking.hear(who, Instant::now()) {
                    tell(Update::Speaking(who));
                }
            }
            _ = tick.tick() => {
                if media.sharing() && media.screen_ended() {
                    media.stop_screen();
                    log.line("the shared screen stopped by itself");
                    tell(Update::Screen(false));
                    say_screen(false, &media, &desc_at, &mut camera_asks);
                }
                // or the others would see its last picture frozen
                if media.camera_stopped() {
                    media.stop_video();
                    log.line("our camera stopped giving pictures");
                    tell(Update::Step("the camera stopped giving pictures".into()));
                    tell(Update::Camera(false));
                    say_camera(false, &media, &camera_at, &ask_at, &mut camera_asks);
                }
                if connected_at.is_some() {
                    let counts = media.counts().await;
                    tell(Update::Counts(counts));
                    if ticks % 5 == 0 {
                        log.line(&format!(
                            "{} sent {} received {} level {:.2} energy {:.2} video lines {} packets {} pictures {}",
                            media.connected(), counts.packets_sent, counts.packets_received, counts.level_in, counts.energy_in, counts.video_tracks, counts.video_packets, counts.video_frames
                        ));
                        let v = counts.video_out;
                        if v.frames > 0 {
                            log.line(&format!(
                                "video out: {} pictures, {} whole ({} asked), {}x{} at {:.0} a second, {:.0} kbit/s, {} packets asked again, held back {:.0} s by the line, {:.0} s by the computer",
                                v.frames, v.keys, v.asked, v.size.0, v.size.1, v.fps, v.bitrate / 1000.0, v.nacks, v.slow_line, v.slow_computer
                            ));
                        }
                    }
                    ticks += 1;
                    if !mic_opened && media.connected() == "Connected" {
                        mic_opened = true;
                        let said = media.open_microphone();
                        log.line(&said);
                        tell(Update::Step(said));
                    }
                    media.settle();
                    match media.follow_pictures().await {
                        Ok(Some(done)) => log.line(&format!("video: {done}")),
                        Ok(None) => {}
                        Err(e) => log.line(&format!("video: could not follow their pictures: {e:#}")),
                    }
                    media.apply_silence();
                    broken = if media.failed() { broken.or(Some(Instant::now())) } else { None };
                    if broken.is_some_and(|t| t.elapsed() > BROKEN_FOR) {
                        bail!("call: the connection was lost");
                    }
                    if let Some((url, every, last)) = &mut keep_alive {
                        if last.elapsed() > *every {
                            *last = Instant::now();
                            let (signaling, url) = (signaling.clone(), url.clone());
                            tokio::spawn(async move {
                                let _ = signaling.post("keeping the call", &url, Some(&serde_json::json!({ "callParticipantUpdate": {} }))).await;
                            });
                        }
                    }
                }
            }
            req = push.next_request() => {
                let req = req?;
                if let Some(path) = std::env::var_os("TTUYRMSH_CALL_TRACE") {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                        let _ = writeln!(f, "{:>6} ms {} {}\n{}\n", started.elapsed().as_millis(), req.url, req.headers, req.text().unwrap_or_default());
                    }
                }
                let Some(path) = req.callback_path().map(str::to_string) else {
                    push.reply(&req, 200, "").await?;
                    continue;
                };
                if !path.contains(&callbacks.call_id) {
                    push.reply(&req, 404, "").await?;
                    continue;
                }
                let body: Value = serde_json::from_str(&req.text()?).unwrap_or(Value::Null);
                let (scope, event) = callback_event(&path).unwrap_or(("", ""));
                log.body(&format!("<- {scope}/{event}"), &body);
                match (scope, event) {
                    ("call", "acceptance") if connected_at.is_some() => {
                        // said again (the media of the same call): nothing new
                        let reply = signal::acceptance_reply(callbacks).to_string();
                        push.reply(&req, 200, &reply).await?;
                    }
                    ("call", "acceptance") => {
                        let sdp = body["callAcceptance"]["mediaContent"]["blob"].as_str().ok_or_else(|| anyhow!("call: acceptance without media"))?;
                        let reply = signal::acceptance_reply(callbacks).to_string();
                        push.reply(&req, 200, &reply).await?;
                        log.sdp("Teams' answer", sdp);
                        media.answered(sdp).await?;
                        let accepted = &body["callAcceptance"];
                        offer_at = accepted["links"]["mediaRenegotiation"].as_str().map(str::to_string);
                        if media.direct() && accepted["mediaContent"]["fromMixer"] == true {
                            log.line("Teams' mixer took the call");
                            media.through_the_mixer();
                        }
                        slots = media.video_slots(sdp);
                        share_slot = media.share_slot(sdp);
                        ask_at = accepted["links"]["applyChannelParameters"].as_str().map(str::to_string);
                        if !slots.is_empty() {
                            log.line(&format!("video: {} lines for the others' cameras{}", slots.len(), if ask_at.is_some() { "" } else { ", and nowhere to ask" }));
                            ask_cameras(&cameras, &slots, look.as_deref(), &mut asked, &ask_at);
                        }
                        ask_share(&shares, &share_slot, &mut share_asked, &ask_at);
                        { let shown = share_shown(&shares, &share_slot, &share_asked); tell_people(&people, &seats, &cameras, &slots, &asked, &mut told, &shown); }
                        desc_at = accepted["links"]["updateMediaDescriptions"].as_str().map(str::to_string);
                        camera_at = media.camera_mid(sdp).zip(desc_at.clone());
                        if media.sends_video() {
                            say_camera(true, &media, &camera_at, &ask_at, &mut camera_asks);
                        }
                        if accepted["controllerName"] == "lobby" {
                            tell(Update::Step("in the lobby: someone must let you in".into()));
                        }
                        // renewed at nine tenths of its life
                        let life = accepted["callKeepAliveInterval"].as_u64().unwrap_or(KEEP_ALIVE_SECONDS).max(60);
                        keep_alive = accepted["links"]["callLeg"].as_str().map(|url| (url.to_string(), Duration::from_secs(life * 9 / 10), Instant::now()));
                        // the answers wait for callbacks we must keep answering
                        let (signaling, done) = (signaling.clone(), failed_tx.clone());
                        match on_answer {
                            OnAnswer::AddBot(thread) => {
                                tell(Update::Step("Teams answered; asking for the test bot".into()));
                                let (url, body) = (conversation.link("addParticipantAndModality")?.to_string(), signal::echo_bot_body(from, thread, callbacks));
                                tokio::spawn(async move {
                                    if let Err(e) = signaling.post("adding the test bot", &url, Some(&body)).await {
                                        let _ = done.send(format!("{e:#}")).await;
                                    }
                                });
                            }
                            OnAnswer::Talk { who, .. } => {
                                live.connected = true;
                                live.leg = accepted["links"]["callLeg"].as_str().map(str::to_string);
                                tell(Update::Step("in the call".into()));
                                people.entry(who.0.clone()).or_insert_with(|| who.1.clone());
                                tell_people(&people, &seats, &cameras, &slots, &asked, &mut told, &None);
                            }
                            OnAnswer::SayMuted(_) => {
                                tell(Update::Step("in the meeting".into()));
                                tell(Update::Muted(muted));
                                say_muted(muted, &mut said);
                            }
                        }
                        connected_at = Some(Instant::now());
                    }
                    ("call", "mediaRenegotiation") => {
                        push.reply(&req, 200, "").await?;
                        let Some(offer) = Renegotiation::from_body(&body) else { continue };
                        log.sdp(if offer.new_peer { "Teams' offer (new connection)" } else { "Teams' offer" }, &offer.sdp);
                        if media.offering() {
                            // both at once: theirs first, ours again after
                            log.line("our camera's offer crossed theirs");
                            media.take_back().await;
                            offered = None;
                            offer_after = after_a_clash();
                        }
                        let was_direct = media.direct();
                        let (what, link, body) = match media.answer(&offer.sdp, offer.new_peer).await {
                            Ok(sdp) => {
                                log.sdp("our answer", &sdp);
                                let carries = if was_direct { signal::direct_modalities(false, media.their_screen().is_some()) } else { signal::modalities(media.takes_video()) };
                                ("answering Teams' offer", "mediaAnswer", signal::media_answer_body(from, callbacks, &sdp, media_leg_id, &carries))
                            }
                            Err(e) => {
                                log.why("could not answer Teams' offer", &format!("{e:#}"));
                                tell(Update::Step(format!("could not answer Teams' new offer: {e:#}")));
                                ("refusing Teams' offer", "rejection", signal::media_failure_body(from, &callbacks.call_id))
                            }
                        };
                        if let Some(url) = offer.links.get(link).cloned() {
                            let signaling = signaling.clone();
                            tokio::spawn(async move {
                                let _ = signaling.post(what, &url, Some(&body)).await;
                            });
                        }
                        if let Some(url) = offer.links.get("mediaRenegotiation") {
                            offer_at = Some(url.clone());
                        }
                        if was_direct && !media.direct() && media.picture_wanted() {
                            no_camera!("the call changed, and no longer takes it");
                        }
                        see_their_pictures!();
                    }
                    ("call", "mediaAnswer") if connected_at.is_some() => {
                        push.reply(&req, 200, "").await?;
                        let answer = &body["mediaAnswer"];
                        if let Some(url) = answer["links"]["mediaAcknowledgement"].as_str().map(str::to_string) {
                            let signaling = signaling.clone();
                            tokio::spawn(async move {
                                let _ = signaling.post("their answer came", &url, None).await;
                            });
                        }
                        let (Some((_, on)), Some(sdp)) = (offered.take(), answer["mediaContent"]["blob"].as_str()) else { continue };
                        log.sdp("their answer", sdp);
                        clashes = 0;
                        match media.answered_again(sdp).await {
                            Ok(()) if on && !media.picture_agreed() => {
                                offer_after = Instant::now() + Duration::from_secs(2);
                                no_camera!("the other side did not take it");
                            }
                            Ok(()) => {}
                            Err(e) => {
                                offer_after = Instant::now() + Duration::from_secs(2);
                                no_camera!(format!("{e:#}"));
                            }
                        }
                        see_their_pictures!();
                    }
                    ("call", "rejection") if connected_at.is_some() => {
                        push.reply(&req, 200, "").await?;
                        if offered.take().is_none() {
                            continue;
                        }
                        media.take_back().await;
                        clashes += 1;
                        offer_after = after_a_clash();
                        // 491: another change was under way there
                        if body["mediaNegotiationFailure"]["code"] != 491 || clashes >= CAMERA_TRIES {
                            no_camera!("the other side did not take it");
                        }
                    }
                    ("call", "controlVideoStreaming") => {
                        push.reply(&req, 200, "").await?;
                        let ask = signal::picture_ask(&body);
                        log.line(&format!("video out: the mixer asks for {ask:?}"));
                        let screen = ask.source.is_some() && ask.source == all_shares.get(&from.mri).copied();
                        if let Err(e) = if screen { media.screen_asked(&ask) } else { media.camera_asked(ask) } {
                            log.line(&format!("video out: {e:#}"));
                        }
                    }
                    // in a meeting, the conversation we subscribed with can end
                    // (409 "failure to resolve ownership" when the meeting's own
                    // already runs, a guest waiting in its lobby): our call goes on,
                    // and ends with its own call/end (as rusty-teams does)
                    ("conversation", "conversationEnd") if in_meeting => {
                        push.reply(&req, 200, "").await?;
                        log.line("a conversation of the meeting ended; the call goes on");
                    }
                    ("conversation", "conversationEnd") | ("call", "end") => {
                        push.reply(&req, 200, "").await?;
                        return Ok(signal::end_words(&body));
                    }
                    // it rings there (some say so with an answer of their own first)
                    ("call", "progress" | "mediaAnswer") if person.is_some() && connected_at.is_none() => {
                        push.reply(&req, 200, "").await?;
                        if event == "mediaAnswer" || body["callProgress"]["status"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("ringing")) {
                            tell(Update::Step("ringing".into()));
                        }
                    }
                    ("conversation", "rosterUpdate") => {
                        push.reply(&req, 200, "").await?;
                        if roster_lobby(&body, &mut lobby) {
                            log.line(&format!("lobby: {} waiting", lobby.len()));
                            tell(Update::Lobby(lobby.clone().into_iter().collect()));
                        }
                        roster_people(&body, &from.mri, &mut people);
                        if let (Some(who), true, true) = (person, people.is_empty(), connected_at.is_some()) {
                            people.insert(who.0.clone(), who.1.clone());
                        }
                        let was = seats.get(&from.mri).cloned().unwrap_or_default();
                        people::take(&mut seats, &body);
                        if let Some(us) = seats.get(&from.mri).filter(|_| body["participants"].get(&from.mri).is_some()) {
                            // an organizer can put it down too
                            let up = us.hand.as_ref().map(|h| h.id.clone());
                            if up.is_some() != hand.is_some() {
                                tell(Update::Hand(up.is_some()));
                            }
                            hand = up;
                            if us.server_muted && !was.server_muted && media.playing() {
                                stop_play!();
                            }
                            if us.server_muted && !was.server_muted && !muted {
                                muted = true;
                                media.mute(true);
                                log.line("someone turned our microphone off");
                                tell(Update::Muted(true));
                                tell(Update::Step("someone turned your microphone off".into()));
                                say_muted(true, &mut said);
                            }
                        }
                        roster_sources(&body, "", &mut all_shares, true);
                        if roster_sources(&body, &from.mri, &mut shares, true) {
                            log.line(&format!("video: {} screen(s) shared", shares.len()));
                            ask_share(&shares, &share_slot, &mut share_asked, &ask_at);
                        }
                        if roster_cameras(&body, &from.mri, &mut cameras) {
                            log.line(&format!("video: {} camera(s) on", cameras.len()));
                            ask_cameras(&cameras, &slots, look.as_deref(), &mut asked, &ask_at);
                        }
                        { let shown = share_shown(&shares, &share_slot, &share_asked); tell_people(&people, &seats, &cameras, &slots, &asked, &mut told, &shown); }
                    }
                    ("conversation", "receiveMessage") => {
                        push.reply(&req, 200, "").await?;
                        for (who, name) in people::reactions(&body).into_iter().filter(|(who, _)| *who != from.mri) {
                            tell(Update::Reaction(who, name));
                        }
                    }
                    ("conversation", "addParticipantFailure") => {
                        push.reply(&req, 200, "").await?;
                        if person.is_some() {
                            return Ok(signal::end_words(body.pointer("/addParticipantFailure").filter(|v| v.is_object()).unwrap_or(&body)));
                        }
                        bail!("call: the test bot did not join");
                    }
                    _ => {
                        push.reply(&req, 200, "").await?;
                        tell(Update::Step(format!("{scope}/{event}")));
                    }
                }
            }
        }
    }
}

/// Who waits in the lobby, from a roster update (a full one or a delta):
/// true when it changed. Waiting: an endpoint in the lobby, none in the call.
fn roster_lobby(body: &Value, lobby: &mut std::collections::BTreeMap<String, String>) -> bool {
    let Some(people) = body["participants"].as_object() else { return false };
    let before = lobby.clone();
    if body["type"] == "MultiPartyEndpoint" {
        lobby.clear();
    }
    for (mri, p) in people {
        let Some(endpoints) = p["endpoints"].as_object() else {
            // a delta without endpoints: gone when it says so
            if p["state"] == "deleted" || p["deleted"] == true {
                lobby.remove(mri);
            }
            continue;
        };
        let waits = endpoints.values().any(|e| e.get("lobby").is_some()) && !endpoints.values().any(|e| e.get("call").is_some());
        if waits {
            lobby.insert(mri.clone(), p["details"]["displayName"].as_str().unwrap_or("").to_string());
        } else {
            lobby.remove(mri);
        }
    }
    *lobby != before
}

/// Who is in the call (in it, not waiting in the lobby), us left out:
/// mri → name, from a roster update (a full one or a delta).
fn roster_people(body: &Value, me: &str, people: &mut std::collections::BTreeMap<String, String>) {
    let Some(all) = body["participants"].as_object() else { return };
    if body["type"] == "MultiPartyEndpoint" {
        people.clear();
    }
    for (mri, p) in all {
        if mri == me {
            continue;
        }
        let in_call = p["endpoints"].as_object().is_some_and(|e| e.values().any(|e| e.get("call").is_some()));
        if in_call {
            let name = p["details"]["displayName"].as_str().unwrap_or("").to_string();
            people.insert(mri.clone(), name);
        } else {
            people.remove(mri);
        }
    }
}

/// Who sends a camera, from a roster update (a full one or a delta), us
/// left out: true when it changed. Screen sharing is not a camera.
fn roster_cameras(body: &Value, me: &str, cameras: &mut std::collections::BTreeMap<String, u32>) -> bool {
    roster_sources(body, me, cameras, false)
}

/// Who shares a screen (`screen`) or sends a camera: mri → source.
fn roster_sources(body: &Value, me: &str, cameras: &mut std::collections::BTreeMap<String, u32>, screen: bool) -> bool {
    let Some(people) = body["participants"].as_object() else { return false };
    let before = cameras.clone();
    if body["type"] == "MultiPartyEndpoint" {
        cameras.clear();
    }
    for (mri, p) in people {
        if mri == me {
            continue;
        }
        let source = p["endpoints"].as_object().into_iter().flat_map(|e| e.values()).flat_map(|e| e["call"]["mediaStreams"].as_array().into_iter().flatten()).find_map(|m| {
            let shared = m["type"] == "applicationsharing-video" || (m["type"] == "video" && m["label"] == "applicationsharing-video");
            let camera = if screen { shared } else { m["type"] == "video" && !shared };
            let sending = matches!(m["direction"].as_str(), Some("sendonly" | "sendrecv"));
            let id = m["sourceId"].as_u64().or_else(|| m["sourceId"].as_str()?.parse().ok())?;
            (camera && sending).then_some(u32::try_from(id).ok()?)
        });
        match source {
            Some(id) => {
                cameras.insert(mri.clone(), id);
            }
            None => {
                cameras.remove(mri);
            }
        }
    }
    *cameras != before
}

#[cfg(test)]
mod tests {
    /// libwebrtc itself, linked and running (the audio devices may be none).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_media_stack_starts() {
        super::check().await.unwrap();
    }

    /// Two of us talk, from computer to computer, as a 1:1 call does: the
    /// offer, the answer and the sound, with no Teams in between.
    #[tokio::test(flavor = "multi_thread")]
    async fn two_computers_talk() {
        use super::{media::Media, signal::Relay, Source};
        let relay = Relay { username: "t".into(), password: "t".into() };
        let (mut caller, mut called) = (Media::new(&relay, Source::Tone).unwrap(), Media::new(&relay, Source::Tone).unwrap());
        let offer = caller.offer_direct().await.unwrap();
        assert!(offer.contains("typ host"));
        let answer = called.take(&offer, false).await.unwrap();
        assert!(answer.contains("typ host"));
        caller.answered(&answer).await.unwrap();
        let mut heard = (0, 0);
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            heard = (caller.counts().await.packets_received, called.counts().await.packets_received);
            if heard.0 > 20 && heard.1 > 20 {
                break;
            }
        }
        assert!(heard.0 > 20 && heard.1 > 20, "heard {heard:?}, {} and {}", caller.connected(), called.connected());
        // a sound in the microphone's place: far louder than the tone, then
        // over by itself, and the tone again
        let loud: Vec<u8> = (0..48_000u32).flat_map(|n| (((n as f64 * 660.0 * std::f64::consts::TAU / 48_000.0).sin() * 30_000.0) as i16).to_le_bytes()).collect();
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data\0\0\0\0".to_vec();
        wav.extend(loud);
        let path = std::env::temp_dir().join(format!("ttuyrmsh-loud-{}.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        caller.mute(true);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        caller.play(&path, Box::new(move || { let _ = tx.send(()); })).unwrap();
        std::fs::remove_file(&path).unwrap();
        let mut most = 0f64;
        let over = loop {
            tokio::select! {
                end = rx.recv() => break end,
                _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => most = most.max(called.counts().await.level_in as f64),
            }
        };
        assert!(over.is_some() && most > 0.5, "the loudest heard: {most}");
        assert!(caller.stop_play() && !caller.stop_play());
        // the microphone was off, and is
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        let after = called.counts().await.level_in;
        assert!(after < 0.05, "still heard: {after}");
        assert!(caller.show(&path, Box::new(|| {})).is_err());
    }

    /// Cameras on and off in a 1:1, both ways, many times: each change is a
    /// new offer, no matter who called.
    #[tokio::test(flavor = "multi_thread")]
    async fn two_computers_see_each_other() {
        use super::{media::Media, signal::Relay, Source, VideoOut};
        use std::sync::{Arc, Mutex};
        type Seen = Arc<Mutex<Vec<String>>>;
        async fn moment() {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        async fn agree(a: &mut Media, b: &mut Media) {
            let offer = a.offer_again().await.unwrap();
            let answer = b.answer(&offer, false).await.unwrap();
            a.answered_again(&answer).await.unwrap();
        }
        /// pictures that came, once enough did (or none did for a while)
        async fn comes(m: &Media, some: bool) -> u64 {
            let from = m.counts().await.video_frames;
            for n in 0..150 {
                moment().await;
                // as the call does, once a second
                if n % 10 == 9 {
                    if let Some(done) = m.follow_pictures().await.unwrap() {
                        println!("HEALED {done}");
                    }
                }
                let now = m.counts().await.video_frames - from;
                if (some && now > 8) || (!some && n > 12) {
                    return now;
                }
            }
            0
        }
        let relay = Relay { username: "t".into(), password: "t".into() };
        let seen: [Seen; 2] = Default::default();
        let make = |n: usize| {
            let mut m = Media::new(&relay, Source::Tone).unwrap();
            let seen = seen[n].clone();
            m.receive_video(None, Some(Arc::new(move |line: &str, _: &[u8]| seen.lock().unwrap().push(line.to_string()))));
            m
        };
        let (mut a, mut b) = (make(0), make(1));
        let offer = a.offer_direct().await.unwrap();
        assert_eq!((offer.matches("m=video").count(), offer.matches("a=inactive").count()), (2, 2), "{offer}");
        let answer = b.take(&offer, false).await.unwrap();
        a.answered(&answer).await.unwrap();
        for _ in 0..100 {
            moment().await;
            if a.connected() == "Connected" && b.connected() == "Connected" {
                break;
            }
        }
        assert_eq!((a.their_camera(), b.their_camera(), a.picture_agreed(), b.picture_agreed()), (None, None, false, false));
        // who was called turns it on first
        b.send_video(VideoOut::Pattern).unwrap();
        agree(&mut b, &mut a).await;
        assert!(b.picture_agreed() && !a.picture_agreed());
        assert!(a.their_camera().is_some() && b.their_camera().is_none());
        assert!(comes(&a, true).await > 8, "the caller sees nothing");
        for round in 0..2 {
            a.send_video(VideoOut::Pattern).unwrap();
            agree(&mut a, &mut b).await;
            assert!(a.picture_agreed() && b.picture_agreed() && b.their_camera().is_some());
            assert!(comes(&b, true).await > 8, "round {round}: the called sees nothing");
            assert!(comes(&a, true).await > 8, "round {round}: the caller lost it");
            // put right on one side alone: both go on
            a.put_right().await;
            assert!(a.picture_agreed() && b.picture_agreed() && a.their_camera().is_some() && b.their_camera().is_some());
            assert!(comes(&a, true).await > 8 && comes(&b, true).await > 8, "round {round}: lost after it was put right");
            // off again; the other's goes on
            a.stop_video();
            agree(&mut a, &mut b).await;
            assert!(!a.picture_agreed() && b.picture_agreed() && b.their_camera().is_none());
            moment().await;
            assert_eq!(comes(&b, false).await, 0, "round {round}");
        }
        // both at once: one gives way, then makes its offer again
        a.send_video(VideoOut::Pattern).unwrap();
        b.stop_video();
        a.offer_again().await.unwrap();
        let theirs = b.offer_again().await.unwrap();
        a.take_back().await;
        let answer = a.answer(&theirs, false).await.unwrap();
        b.answered_again(&answer).await.unwrap();
        if a.picture_wanted() != a.picture_agreed() {
            agree(&mut a, &mut b).await;
        }
        assert!(a.picture_agreed() && !b.picture_agreed());
        assert!(comes(&b, true).await > 8, "nothing after the clash");
        // the sound went on all along, and each picture came once
        let heard = (a.counts().await.packets_received, b.counts().await.packets_received);
        moment().await;
        moment().await;
        assert!(a.counts().await.packets_received > heard.0 && b.counts().await.packets_received > heard.1);
        assert_eq!((a.counts().await.video_tracks, b.counts().await.video_tracks), (1, 1));
        let lines = |n: usize| seen[n].lock().unwrap().iter().filter(|l| *l != "me").cloned().collect::<std::collections::BTreeSet<_>>();
        assert_eq!((lines(0).len(), lines(1).len()), (1, 1));
    }

    /// What a made-up Teams pushes to one side of the call below.
    struct Pushed(tokio::sync::mpsc::UnboundedReceiver<super::trouter::Request>);

    impl super::Callbacks for Pushed {
        async fn next_request(&mut self) -> anyhow::Result<super::trouter::Request> {
            match self.0.recv().await {
                Some(r) => Ok(r),
                None => std::future::pending().await,
            }
        }

        async fn reply(&mut self, _: &super::trouter::Request, _: u16, _: &str) -> anyhow::Result<()> {
            Ok(())
        }
    }

    /// The whole of a 1:1's camera, with a made-up Teams that carries the
    /// messages: buttons pressed on both sides, at once too, and a refusal.
    #[tokio::test(flavor = "multi_thread")]
    async fn cameras_go_on_and_off_through_teams() {
        use super::{media::Media, signal::*, *};
        use serde_json::json;
        use std::sync::{Arc, Mutex};
        #[derive(Default)]
        struct Side {
            camera: bool,
            sees: bool,
            steps: Vec<String>,
        }
        let relay = Relay { username: "t".into(), password: "t".into() };
        let (mut a, mut b) = (Media::new(&relay, Source::Tone).unwrap(), Media::new(&relay, Source::Tone).unwrap());
        for m in [&mut a, &mut b] {
            m.receive_video(None, None);
        }
        let offer = a.offer_direct().await.unwrap();
        let answer = b.take(&offer, false).await.unwrap();
        a.answered(&answer).await.unwrap();

        let (posts_tx, mut posts) = tokio::sync::mpsc::unbounded_channel::<(String, serde_json::Value)>();
        let mut pushes = Vec::new();
        let mut words = Vec::new();
        let mut sides = Vec::new();
        for (me, them, mut media) in [("a", "b", a), ("b", "a", b)] {
            let (push_tx, push_rx) = tokio::sync::mpsc::unbounded_channel();
            let (word_tx, mut word_rx) = tokio::sync::mpsc::unbounded_channel();
            let side: Arc<Mutex<Side>> = Default::default();
            pushes.push(push_tx);
            words.push(word_tx);
            sides.push(side.clone());
            let posts = posts_tx.clone();
            let (me, them) = (me.to_string(), them.to_string());
            tokio::spawn(async move {
                let mut signaling = Signaling::new(reqwest::Client::new(), String::new(), Log::default());
                signaling.made_up = Some(posts);
                let from = Participant { mri: format!("8:{me}"), display_name: me.clone(), endpoint_id: String::new(), participant_id: String::new() };
                let who = (format!("8:{them}"), them);
                let links = [("mediaRenegotiation".to_string(), format!("https://t/{me}/offer"))].into_iter().collect();
                let tell = |u: Update| {
                    let mut s = side.lock().unwrap();
                    match u {
                        Update::Camera(on) => s.camera = on,
                        Update::People(p) => s.sees = p.iter().any(|p| p.camera && p.line.is_some()),
                        Update::Step(t) => s.steps.push(t),
                        _ => {}
                    }
                };
                let _ = run(&mut Pushed(push_rx), &signaling, &Conversation::default(), &from, &CallbackLinks::new("https://p", &me), &mut media, Some(VideoOut::Pattern), OnAnswer::Talk { who: &who, taken: Some(&links) }, Duration::from_secs(600), &mut word_rx, &Log::default(), "leg", &tell, &mut Live::default()).await;
            });
        }
        // Teams: one offer at a time (491 to the other), its answer goes back
        let refuse = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let refusing = refuse.clone();
        let clashes = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let clashed = clashes.clone();
        tokio::spawn(async move {
            let push = |side: usize, event: &str, body: serde_json::Value| {
                let me = ["a", "b"][side];
                let _ = pushes[side].send(trouter::Request { id: json!(1), url: format!("/p/callAgent/{me}/t/call/{event}/"), headers: json!({}), body: body.to_string() });
            };
            let mut open = false;
            while let Some((url, body)) = posts.recv().await {
                let side = usize::from(url.contains("/b/"));
                if url.ends_with("/offer") {
                    let n = &body["mediaNegotiation"];
                    assert_eq!((&n["mediaContent"]["requiredFeatures"], &n["mediaContent"]["newOffer"]), (&json!("nonByPass"), &json!(false)));
                    let no = |code: u32| json!({ "mediaNegotiationFailure": { "code": code } });
                    if refusing.load(std::sync::atomic::Ordering::SeqCst) {
                        push(side, "rejection", no(488));
                    } else if std::mem::replace(&mut open, true) {
                        clashed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        push(side, "rejection", no(491));
                    } else {
                        // on its way for a moment, so two can cross
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        push(1 - side, "mediaRenegotiation", json!({ "mediaNegotiation": { "mediaContent": n["mediaContent"], "links": { "mediaAnswer": format!("https://t/{}/answer", ["a", "b"][side]), "rejection": "https://t/a/no" } } }));
                    }
                } else if url.ends_with("/answer") {
                    open = false;
                    push(side, "mediaAnswer", body);
                } else if url.ends_with("/no") {
                    panic!("an offer could not be answered");
                }
            }
        });
        let settles = |want: [(bool, bool); 2]| {
            let sides = sides.clone();
            async move {
                let mut now = Vec::new();
                for _ in 0..200 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    now = sides.iter().map(|s| { let s = s.lock().unwrap(); (s.camera, s.sees) }).collect();
                    if now == want {
                        return;
                    }
                }
                panic!("wanted {want:?}, got {now:?}, {:?}", sides.iter().map(|s| s.lock().unwrap().steps.clone()).collect::<Vec<_>>());
            }
        };
        let press = |n: usize| words[n].send(Command::ToggleCamera).unwrap();
        // (its camera is on, it sees the other's)
        press(0);
        settles([(true, false), (false, true)]).await;
        press(1);
        settles([(true, true), (true, true)]).await;
        press(0);
        settles([(false, true), (true, false)]).await;
        // both at once
        press(0);
        press(1);
        settles([(true, false), (false, true)]).await;
        press(1);
        press(0);
        settles([(false, true), (true, false)]).await;
        press(1);
        settles([(false, false), (false, false)]).await;
        // refused: the button goes back off, and we are told why
        refuse.store(true, std::sync::atomic::Ordering::SeqCst);
        press(0);
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if sides[0].lock().unwrap().steps.iter().any(|s| s.contains("did not take it")) {
                break;
            }
        }
        settles([(false, false), (false, false)]).await;
        assert!(sides[0].lock().unwrap().steps.iter().any(|s| s == "the camera: the other side did not take it"));
        // and works again after
        refuse.store(false, std::sync::atomic::Ordering::SeqCst);
        press(0);
        settles([(true, false), (false, true)]).await;
        println!("{} crossed", clashes.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// A refused line as Teams writes it: its kind, port 0 and nothing else.
    fn bare(sdp: &str) -> String {
        let (head, lines) = sdp.split_at(sdp.find("m=").unwrap());
        let lines = lines.split("\r\nm=").map(|l| {
            let l = l.trim_start_matches("m=").trim_end();
            if l.starts_with("video 0 ") { "m=video 0 RTP/SAVP 34\r\n".to_string() } else { format!("m={l}\r\n") }
        });
        head.to_string() + &lines.collect::<String>()
    }

    /// Someone on Teams shares their screen in a 1:1, as they do: the line
    /// offered sending only, refused (port 0) once it ends, and the same one
    /// again. Our camera goes on and off all the while.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_screen_shared_in_a_one_to_one() {
        use super::{media::Media, *};
        use serde_json::json;
        use std::sync::{Arc, Mutex};
        type Posts = tokio::sync::mpsc::UnboundedReceiver<(String, serde_json::Value)>;
        #[derive(Default)]
        struct Seen {
            screen: Option<String>,
            pictures: Vec<String>,
            steps: Vec<String>,
        }
        /// what we post next: an answer, an offer, a refusal
        async fn posted(posts: &mut Posts, end: &str) -> serde_json::Value {
            loop {
                let (url, body) = tokio::time::timeout(Duration::from_secs(8), posts.recv()).await.unwrap_or_else(|_| panic!("no {end}")).unwrap();
                assert!(!url.ends_with("/no"), "an offer of theirs was refused");
                if url.ends_with(end) {
                    return body;
                }
            }
        }
        let relay = Relay { username: "t".into(), password: "t".into() };
        let (mut us, mut ana) = (Media::new(&relay, Source::Tone).unwrap(), Media::new(&relay, Source::Tone).unwrap());
        let seen: Arc<Mutex<Seen>> = Default::default();
        let sink = seen.clone();
        us.receive_video(None, Some(Arc::new(move |line: &str, _: &[u8]| sink.lock().unwrap().pictures.push(line.to_string()))));
        ana.receive_video(None, None);
        let offer = us.offer_direct().await.unwrap();
        let answer = ana.take(&offer, false).await.unwrap();
        us.answered(&answer).await.unwrap();

        let (posts_tx, mut posts) = tokio::sync::mpsc::unbounded_channel();
        let (push_tx, push_rx) = tokio::sync::mpsc::unbounded_channel();
        let (words, mut word_rx) = tokio::sync::mpsc::unbounded_channel();
        let side = seen.clone();
        tokio::spawn(async move {
            let mut signaling = Signaling::new(reqwest::Client::new(), String::new(), Log::default());
            signaling.made_up = Some(posts_tx);
            let from = Participant { mri: "8:us".into(), display_name: "us".into(), endpoint_id: String::new(), participant_id: String::new() };
            let who = ("8:ana".to_string(), "Ana".to_string());
            let links = [("mediaRenegotiation".to_string(), "https://t/us/offer".to_string())].into_iter().collect();
            let tell = |u: Update| {
                let mut s = side.lock().unwrap();
                match u {
                    Update::People(p) => s.screen = p.iter().find_map(|p| p.screen.clone()),
                    Update::Step(t) => s.steps.push(t),
                    _ => {}
                }
            };
            let _ = run(&mut Pushed(push_rx), &signaling, &Conversation::default(), &from, &CallbackLinks::new("https://p", "us"), &mut us, Some(VideoOut::Pattern), OnAnswer::Talk { who: &who, taken: Some(&links) }, Duration::from_secs(600), &mut word_rx, &Log::default(), "leg", &tell, &mut Live::default()).await;
        });
        let push = |event: &str, body: serde_json::Value| {
            push_tx.send(trouter::Request { id: json!(1), url: format!("/p/callAgent/us/t/call/{event}/"), headers: json!({}), body: body.to_string() }).unwrap();
        };
        let theirs = |sdp: &str| push("mediaRenegotiation", json!({ "mediaNegotiation": { "mediaContent": { "blob": sdp, "newOffer": false }, "links": { "mediaAnswer": "https://t/us/answer", "rejection": "https://t/us/no" } } }));
        // whether we see the screen, and its pictures come
        let sees = |want: bool, when: &'static str| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().pictures.clear();
                for _ in 0..80 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    let s = seen.lock().unwrap();
                    let come = s.screen.as_ref().map_or(0, |l| s.pictures.iter().filter(|p| *p == l).count());
                    if if want { come > 3 } else { s.screen.is_none() } {
                        return;
                    }
                }
                let s = seen.lock().unwrap();
                panic!("{when}: screen {:?}, pictures of {:?}, {:?}", s.screen, s.pictures.iter().collect::<std::collections::BTreeSet<_>>(), s.steps);
            }
        };
        let mut line = None;
        for _ in 0..2 {
            // the first time on the line of our own offer, the second on the
            // one refused meanwhile, by the same name
            let mut offer = ana.offer_screen().await;
            let mid = ana.share_mid_now();
            let name = line.get_or_insert_with(|| mid.clone()).clone();
            if name != mid {
                offer = offer.replace(&format!("a=mid:{mid}\r\n"), &format!("a=mid:{name}\r\n"));
                let bundle = offer.lines().find(|l| l.starts_with("a=group:BUNDLE")).unwrap().to_string();
                let renamed = bundle.split(' ').map(|m| if m == mid { name.as_str() } else { m }).collect::<Vec<_>>().join(" ");
                offer = offer.replace(&bundle, &renamed);
                // (its packets would still say the other name)
                offer = offer.lines().filter(|l| !l.contains("sdes:mid")).map(|l| format!("{l}\r\n")).collect();
            }
            assert!(offer.contains("a=sendonly"), "{offer}");
            theirs(&offer);
            let body = posted(&mut posts, "/answer").await;
            assert_eq!(body["mediaAnswer"]["callModalities"], json!(["Audio", "ScreenViewer"]));
            ana.answered_again(body["mediaAnswer"]["mediaContent"]["blob"].as_str().unwrap()).await.unwrap();
            sees(true, "shared").await;
            assert_eq!(seen.lock().unwrap().screen.as_ref(), Some(&name));
            // our camera on and off: the screen stays
            for on in [true, false] {
                if name != mid {
                    break;
                }
                words.send(Command::ToggleCamera).unwrap();
                let body = posted(&mut posts, "/offer").await;
                let n = &body["mediaNegotiation"];
                assert_eq!(n["callModalities"], if on { json!(["Audio", "Video", "ScreenViewer"]) } else { json!(["Audio", "ScreenViewer"]) });
                let answer = ana.answer(n["mediaContent"]["blob"].as_str().unwrap(), false).await.unwrap();
                push("mediaAnswer", json!({ "mediaAnswer": { "mediaContent": { "blob": answer } } }));
                sees(true, if on { "with our camera" } else { "with our camera off again" }).await;
                assert_eq!(ana.their_camera().is_some(), on);
            }
            // over: they refuse the line, and say so with nothing else in it
            ana.unshare();
            let offer = bare(&ana.offer_again().await.unwrap());
            assert!(offer.contains("m=video 0 RTP/SAVP 34\r\n"), "{offer}");
            theirs(&offer);
            let body = posted(&mut posts, "/answer").await;
            assert_eq!(body["mediaAnswer"]["callModalities"], json!(["Audio"]));
            ana.answered_again(body["mediaAnswer"]["mediaContent"]["blob"].as_str().unwrap()).await.unwrap();
            sees(false, "over").await;
            if name != mid {
                // (Ana here would not know our offer's name for it)
                break;
            }
            // our camera with no screen there: its line is refused, not idle
            // (Teams answers 415 to an idle one)
            words.send(Command::ToggleCamera).unwrap();
            let body = posted(&mut posts, "/offer").await;
            let ours = body["mediaNegotiation"]["mediaContent"]["blob"].as_str().unwrap().to_string();
            assert!(ours.contains("m=video 0 "), "{ours}");
            let answer = bare(&ana.answer(&ours, false).await.unwrap());
            push("mediaAnswer", json!({ "mediaAnswer": { "mediaContent": { "blob": answer } } }));
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            words.send(Command::ToggleCamera).unwrap();
            let body = posted(&mut posts, "/offer").await;
            let answer = bare(&ana.answer(body["mediaNegotiation"]["mediaContent"]["blob"].as_str().unwrap(), false).await.unwrap());
            push("mediaAnswer", json!({ "mediaAnswer": { "mediaContent": { "blob": answer } } }));
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    /// Someone whose program takes no camera (ttuyrmsh up to 0.2.2): the
    /// call goes on, and we know they don't see us.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_camera_the_other_side_refuses() {
        use super::{media::Media, signal::Relay, Source, VideoOut};
        let relay = Relay { username: "t".into(), password: "t".into() };
        let (mut a, mut b) = (Media::new(&relay, Source::Tone).unwrap(), Media::new(&relay, Source::Tone).unwrap());
        a.receive_video(None, None);
        let offer = a.offer_direct().await.unwrap();
        let answer = b.take(&offer, false).await.unwrap();
        a.answered(&answer).await.unwrap();
        for _ in 0..2 {
            a.send_video(VideoOut::Pattern).unwrap();
            let offer = a.offer_again().await.unwrap();
            let answer = b.answer(&offer, false).await.unwrap();
            a.answered_again(&answer).await.unwrap();
            assert!(!a.picture_agreed());
            a.stop_video();
        }
        let mut heard = (0, 0);
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            heard = (a.counts().await.packets_received, b.counts().await.packets_received);
            if heard.0 > 20 && heard.1 > 20 {
                break;
            }
        }
        assert!(heard.0 > 20 && heard.1 > 20, "{heard:?}");
    }

    /// Which device each stream of ours is on, as PipeWire links them:
    /// (records from, plays to).
    #[cfg(target_os = "linux")]
    fn sound_links() -> (Vec<String>, Vec<String>) {
        let out = std::process::Command::new("pw-dump").output().unwrap();
        let all: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let all = all.as_array().unwrap();
        let name = |id: &serde_json::Value| all.iter().find(|o| o["id"] == *id).and_then(|o| o["info"]["props"]["node.name"].as_str()).unwrap_or_default().to_string();
        let mut links: std::collections::BTreeSet<(String, String)> = Default::default();
        for l in all.iter().filter(|o| o["type"] == "PipeWire:Interface:Link") {
            links.insert((name(&l["info"]["output-node-id"]), name(&l["info"]["input-node-id"])));
        }
        let from = links.iter().filter(|(a, _)| a.starts_with("Mic")).map(|(a, _)| a.clone()).collect();
        (from, links.iter().filter(|(_, b)| b.starts_with("Out")).map(|(_, b)| b.clone()).collect())
    }

    /// Another microphone and speaker while the call goes on. On made-up
    /// devices only: `python3 -I bench/sound.py cargo test … -- --ignored sound_devices`.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs bench/sound.py's made-up devices"]
    async fn sound_devices_change_in_a_call() {
        use super::{media::Media, signal::Relay, Devices, Source};
        let wait = |ms| tokio::time::sleep(std::time::Duration::from_millis(ms));
        let relay = Relay { username: "t".into(), password: "t".into() };
        let (mut us, mut them) = (Media::new(&relay, Source::Device).unwrap(), Media::new(&relay, Source::Tone).unwrap());
        let mut d = Devices::default();
        us.sound_devices(&mut d);
        let ids = |l: &[super::Device]| l.iter().map(|d| d.id.clone()).collect::<Vec<_>>();
        println!("{d:?}");
        assert!(ids(&d.microphones).starts_with(&["".into()]) && ids(&d.microphones).contains(&"Mic B".into()), "{d:?}");
        // before the call: kept for when they open
        assert!(us.pick_microphone("Mic B").unwrap());
        assert!(us.pick_speaker("Out B").unwrap());
        assert!(!us.pick_microphone("gone").unwrap());
        let offer = us.offer_direct().await.unwrap();
        let answer = them.take(&offer, false).await.unwrap();
        us.answered(&answer).await.unwrap();
        for _ in 0..100 {
            wait(100).await;
            if us.connected() == "Connected" {
                break;
            }
        }
        println!("{}", us.open_microphone());
        wait(1500).await;
        assert_eq!(sound_links(), (vec!["Mic B".to_string()], vec!["Out B".to_string()]));
        for (mic, out) in [("Mic A", "Out A"), ("Mic B", "Out B"), ("Mic A", "Out B")] {
            assert!(us.pick_microphone(mic).unwrap() && us.pick_speaker(out).unwrap());
            let before = (us.counts().await.packets_received, them.counts().await.packets_received);
            wait(1500).await;
            assert_eq!(sound_links(), (vec![mic.to_string()], vec![out.to_string()]));
            let after = (us.counts().await.packets_received, them.counts().await.packets_received);
            assert!(after.0 > before.0 + 20 && after.1 > before.1 + 20, "{before:?} {after:?}");
        }
        assert!(us.pick_microphone("").unwrap() && us.pick_speaker("").unwrap());
        wait(1500).await;
        let (from, to) = sound_links();
        assert_eq!((from.len(), to.len()), (1, 1), "{from:?} {to:?}");
    }

    #[test]
    fn cameras_keep_their_lines_and_the_one_looked_at_gets_one() {
        use super::{share_out, signal::Detail, CAMERAS};
        let many = |n: u32| (0..n).map(|i| (format!("8:orgid:p{i:02}"), 100 + i)).collect::<std::collections::BTreeMap<_, _>>();
        let sources = |l: &[Option<super::Asked>]| l.iter().flatten().map(|(s, _)| *s).collect::<Vec<_>>();
        // nine at once, small
        let mut cameras = many(9);
        let nine = share_out(&cameras, None, &[None; CAMERAS]);
        assert_eq!(sources(&nine), (100..109).collect::<Vec<_>>());
        assert!(nine.iter().flatten().all(|(_, d)| *d == Detail::Small));
        // the first leaves: nobody else moves, and a new one takes its line
        cameras.remove("8:orgid:p00");
        let eight = share_out(&cameras, None, &nine);
        assert_eq!(eight[0], None);
        assert_eq!(eight[1..], nine[1..]);
        cameras.insert("8:orgid:zoe".into(), 200);
        assert_eq!(share_out(&cameras, None, &eight)[0], Some((200, Detail::Small)));
        // more than fit: the one looked at takes a line from one other, sharp
        let cameras = many(12);
        let full = share_out(&cameras, None, &[None; CAMERAS]);
        let looking = share_out(&cameras, Some("8:orgid:p11"), &full);
        assert_eq!(looking.iter().flatten().count(), CAMERAS);
        assert!(looking.contains(&Some((111, Detail::Big))));
        assert_eq!(looking.iter().zip(&full).filter(|(a, b)| a != b).count(), 1);
        // one or two: sharp
        assert!(share_out(&many(2), None, &[None; CAMERAS]).iter().flatten().all(|(_, d)| *d == Detail::Big));
    }

    #[test]
    fn cameras_from_the_roster() {
        let mut cameras = Default::default();
        let on = serde_json::json!({ "participants": {
            "8:me": { "endpoints": { "e": { "call": { "mediaStreams": [{ "type": "video", "direction": "sendrecv", "sourceId": 1 }] } } } },
            "8:teamsvisitor:ana": { "endpoints": { "e": { "call": { "mediaStreams": [
                { "type": "audio", "direction": "sendrecv", "sourceId": 40 },
                { "type": "video", "label": "applicationsharing-video", "direction": "sendonly", "sourceId": 41 },
                { "type": "video", "direction": "sendrecv", "sourceId": "42" }] } } } } } });
        assert!(super::roster_cameras(&on, "8:me", &mut cameras));
        assert_eq!(cameras.into_iter().collect::<Vec<_>>(), vec![("8:teamsvisitor:ana".to_string(), 42)]);
        let mut cameras = Default::default();
        let off = serde_json::json!({ "participants": { "8:teamsvisitor:ana": { "endpoints": { "e": { "call": { "mediaStreams": [{ "type": "video", "direction": "inactive", "sourceId": 42 }] } } } } } });
        assert!(!super::roster_cameras(&off, "8:me", &mut cameras));
    }

    #[test]
    fn the_lobby_from_the_roster() {
        let mut lobby = Default::default();
        let waiting = serde_json::json!({ "participants": { "8:teamsvisitor:x": { "details": { "displayName": "Ana" }, "endpoints": { "e1": { "lobby": {} } } } } });
        assert!(super::roster_lobby(&waiting, &mut lobby));
        assert_eq!(lobby.values().collect::<Vec<_>>(), ["Ana"]);
        let admitted = serde_json::json!({ "participants": { "8:teamsvisitor:x": { "endpoints": { "e1": { "call": {} } } } } });
        assert!(super::roster_lobby(&admitted, &mut lobby));
        assert!(lobby.is_empty());
    }

    #[test]
    fn a_callback_splits() {
        assert_eq!(super::callback_event("callAgent/c1/ab12cd34/call/acceptance/"), Some(("call", "acceptance")));
        assert_eq!(super::callback_event("callAgent/c1"), None);
        assert_eq!(super::uuid().len(), 36);
    }
}
