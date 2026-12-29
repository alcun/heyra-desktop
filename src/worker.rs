//! The background worker: loads the model, owns the microphone, and turns
//! push-to-talk presses into pasted text. The UI only reads `State`.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::engine::{Ahead, Engine, Transducer};
use crate::model::Choice;
use crate::hotkey::Key;
use crate::record::Recorder;
use crate::sound::Cue;
use crate::ting::Event as TingEvent;
use crate::store::{self, Entry};

#[derive(Clone, Copy, PartialEq)]
pub enum Phase {
    Loading,
    Ready,
    Listening,
    Transcribing,
    Error,
}

pub struct State {
    pub phase: Phase,
    pub message: String,
    pub level: f32,
    pub history: Vec<Entry>,
    pub devices: Vec<crate::mics::Mic>,
    pub mic: Option<String>,
    pub mic_in_use: String,
    pub sample_rate: u32,
    /// Model download progress, 0..1, while downloading.
    pub progress: Option<f32>,
    pub checks: crate::setup::Checks,
    /// Something the user must fix before push-to-talk works (e.g. a permission).
    pub blocker: Option<String>,
    /// A double-tap take is running; the orb shows an X and a tick.
    pub hands_free: bool,
    /// A TING has been heard on the microphone in use.
    pub ting_heard: bool,
    /// The microphone may be opened. On the first run it waits for the welcome
    /// window, so macOS's question comes after Heyra has said why.
    pub mic_go: bool,
    /// A TING's disk is mounted (plugged in over USB-C): whether it's set up for Heyra.
    pub ting_disk: Option<bool>,
    /// How the last TING setup went, for Settings.
    pub ting_note: Option<String>,
    /// A short note shown above the dot: a quiet lead word, the news, and when.
    pub toast: Option<(String, String, Instant)>,
    /// The speech model in use (or loading, at the start).
    pub model: Choice,
    /// A model being downloaded or loaded to take over from `model`.
    pub switching: Option<Choice>,
    /// The model that couldn't be loaded, and why, in words for the person.
    pub model_error: Option<(Choice, String)>,
    /// A download stopped and tries again by itself: why, and when.
    pub retry: Option<(String, Instant)>,
    /// The take's words so far, while talking and until they're pasted; then the
    /// finished text, shown until `draft_until`.
    pub draft: String,
    pub draft_until: Option<Instant>,
    /// A take with nowhere to go (nothing had focus), offered to copy, and when.
    pub held: Option<(String, Instant)>,
}

pub type Shared = Arc<Mutex<State>>;

pub enum Cmd {
    Key(Key),
    SetMic(Option<String>),
    /// The orb's X: end the hands-free take and keep it in History, but don't paste it.
    Discard,
    /// The orb's tick: end the hands-free take and paste it, as a tap of fn does.
    Finish,
    /// Press a key (with cmd when set): the TING's buttons.
    Press(u16, bool),
    /// Listen with this model from now on: download it if needed, then switch.
    UseModel(Choice),
}

/// A model downloading and loading on its own thread.
struct Loader {
    choice: Choice,
    cancel: Arc<AtomicBool>,
    handle: std::thread::JoinHandle<Result<Box<dyn Engine>, String>>,
}

impl Loader {
    fn start(state: &Shared, choice: Choice) -> Loader {
        let cancel = Arc::new(AtomicBool::new(false));
        let handle = {
            let (state, choice, cancel) = (state.clone(), choice.clone(), cancel.clone());
            std::thread::spawn(move || -> Result<Box<dyn Engine>, String> {
                // Every write checks `cancel` while holding the lock, and a replaced loader
                // is cancelled before the state is reset for its successor, so nothing
                // stale lands after the reset. Messages are for the first load; a switch
                // shows in Settings, not the dot.
                let update = |change: &dyn Fn(&mut State)| {
                    let mut s = state.lock().unwrap();
                    if !cancel.load(Ordering::Relaxed) {
                        change(&mut s);
                    }
                };
                let say = |text: String| update(&|s: &mut State| if s.phase == Phase::Loading { s.message = text.clone() });
                let dir = match (crate::model::find(&choice), &choice) {
                    (Some(dir), _) => dir,
                    (None, Choice::Listed(id)) => {
                        let model = crate::model::by_id(id).ok_or("that model isn't on the list")?;
                        let got = model.download(&cancel, |p| match p {
                            crate::model::Progress::Bytes(done, total) => {
                                let mb = |b: u64| b / 1_000_000;
                                update(&|s: &mut State| {
                                    s.progress = (total > 0).then(|| done as f32 / total as f32);
                                    s.retry = None;
                                });
                                say(if total > 0 {
                                    format!("Downloading the voice model, once: {} of {} MB", mb(done), mb(total))
                                } else {
                                    format!("Downloading the voice model, once: {} MB", mb(done))
                                });
                            }
                            crate::model::Progress::Retrying { reason, at } => {
                                update(&|s: &mut State| s.retry = Some((reason.clone(), at)));
                                say(format!("{reason} Trying again soon."));
                            }
                        });
                        update(&|s: &mut State| {
                            s.progress = None;
                            s.retry = None;
                        });
                        got.map_err(|e| e.message())?
                    }
                    (None, Choice::Folder(dir)) => return Err(format!("{} isn't there any more", dir.display())),
                };
                // A folder of the person's choosing is tried in a separate process first.
                if let Choice::Folder(_) = &choice {
                    crate::model::check_folder(&dir)?;
                }
                say("Loading the voice model…".into());
                let engine = Transducer::load(&dir)?;
                store::log(&format!("model loaded: {}", dir.display()));
                Ok(Box::new(engine))
            })
        };
        Loader { choice, cancel, handle }
    }

    /// Stop it; the thread finishes on its own and its result is dropped.
    fn cancel(self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn join(self) -> Result<Box<dyn Engine>, String> {
        self.handle.join().unwrap_or_else(|_| Err("the voice model crashed while loading".into()))
    }
}

pub fn new_state() -> Shared {
    Arc::new(Mutex::new(State {
        phase: Phase::Loading,
        message: "Starting…".into(),
        level: 0.0,
        history: store::load_history(),
        devices: crate::mics::list(),
        mic: store::load_settings().mic,
        mic_in_use: String::new(),
        sample_rate: 0,
        progress: None,
        checks: crate::setup::check(),
        blocker: None,
        hands_free: false,
        ting_heard: false,
        mic_go: store::load_settings().onboarded || crate::setup::check().mic != crate::setup::Mic::Unknown,
        toast: None,
        ting_disk: None,
        ting_note: None,
        model: Choice::saved(),
        switching: None,
        model_error: None,
        retry: None,
        draft: String::new(),
        draft_until: None,
        held: None,
    }))
}

fn fail(state: &Shared, message: String) {
    store::log(&format!("error: {message}"));
    let mut s = state.lock().unwrap();
    s.phase = Phase::Error;
    s.message = message;
}

/// The named microphone, or the system default if that one won't open.
fn open_mic(state: &Shared, name: Option<&str>) -> Option<Recorder> {
    let opened = Recorder::open(name).or_else(|e| match name {
        Some(_) => Recorder::open(None).map_err(|_| e),
        None => Err(e),
    });
    match opened {
        Ok(recorder) => {
            let mut s = state.lock().unwrap();
            s.mic_in_use = recorder.device_name.clone();
            s.sample_rate = recorder.sample_rate;
            Some(recorder)
        }
        Err(e) => {
            // Tried again every couple of seconds: said and logged once.
            let known = {
                let s = state.lock().unwrap();
                s.phase == Phase::Error && s.message == e
            };
            if !known {
                fail(state, e);
            }
            None
        }
    }
}

/// How long the finished text stays above the orb after it's pasted.
const CAPTION_LINGERS: Duration = Duration::from_millis(1600);

/// Longest single take; a stuck key or a forgotten hands-free take ends here.
const MAX_TAKE_SECS: f32 = 30.0 * 60.0;
/// How often to look for microphones plugged in or taken out.
const MIC_SCAN: Duration = Duration::from_secs(2);
/// A press shorter than this is a tap, not push-to-talk.
const TAP: Duration = Duration::from_millis(300);
/// Two taps this close together start hands-free.
const DOUBLE_TAP: Duration = Duration::from_millis(500);

/// The Settings switch for the words above the orb while talking. Off, no drafts are made.
pub static SHOW_WORDS: AtomicBool = AtomicBool::new(true);

/// Dictation is on. Off, from the menu, push-to-talk does nothing until it's back on or
/// Heyra is opened again: never saved, so nobody finds Heyra not working one morning.
pub static DICTATION: AtomicBool = AtomicBool::new(true);

/// The Settings switch for keeping the microphone open between takes.
pub static KEEP_MIC_READY: AtomicBool = AtomicBool::new(true);

/// The Settings switch for muting the Mac while a take records.
pub static MUTE_WHILE_TALKING: AtomicBool = AtomicBool::new(false);
/// While a take records: 0 leave the sound, 1 mute it, 2 turn it down to a third.
pub static WHILE_TALKING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn while_talking_from(settings: &store::Settings) -> u8 {
    match settings.while_talking.as_deref() {
        Some("mute") => 1,
        Some("lower") => 2,
        Some(_) => 0,
        None => settings.mute_while_talking as u8,
    }
}

/// The Mac's sound, muted for a take and put back as it was.
#[derive(Default)]
struct Mute {
    on: bool,
    /// It was already muted, so leave it muted after.
    was_muted: bool,
    /// Turned down rather than muted: the volume to put back.
    was_volume: Option<f32>,
    /// This take muted it, so unmuting is ours to do.
    muted: bool,
}

/// What a take changed about the Mac's sound, kept on disk until it's put back, so a
/// quit or crash mid-take is undone at the next start.
fn sound_note() -> std::path::PathBuf {
    store::dir().join("sound-to-restore.txt")
}

/// At start: put back sound a previous run changed and never restored.
pub fn restore_sound_left_over() {
    let Ok(note) = std::fs::read_to_string(sound_note()) else { return };
    match note.trim() {
        "muted" => {
            crate::mics::mute_output(false);
        }
        v => {
            if let Ok(v) = v.parse::<f32>() {
                crate::mics::set_output_volume(v);
            }
        }
    }
    let _ = std::fs::remove_file(sound_note());
    store::log("put back the sound a previous run left changed");
}

impl Mute {
    fn engage(&mut self, mode: u8) {
        if self.on {
            return;
        }
        self.on = true;
        if mode == 2 {
            // Only remembered if it was really turned down, so only that is put back.
            if let Some(v) = crate::mics::output_volume() {
                let _ = std::fs::write(sound_note(), v.to_string());
                self.was_volume = crate::mics::set_output_volume(v / 3.0).then_some(v);
            }
        } else {
            let _ = std::fs::write(sound_note(), "muted");
            if let Some(was) = crate::mics::mute_output(true) {
                self.was_muted = was;
                self.muted = !was;
            }
        }
        if self.was_volume.is_none() && !self.muted {
            let _ = std::fs::remove_file(sound_note());
        }
    }

    fn restore(&mut self) {
        if !std::mem::take(&mut self.on) {
            return;
        }
        if let Some(v) = self.was_volume.take() {
            crate::mics::set_output_volume(v);
        }
        if std::mem::take(&mut self.muted) {
            crate::mics::mute_output(false);
        }
        let _ = std::fs::remove_file(sound_note());
    }
}

/// How soon after push-to-talk another key means a shortcut, not talking.
const SHORTCUT: Duration = Duration::from_secs(1);

/// The app the last take was pasted into, and when: a take that follows it there soon
/// after is spaced from it. Cleared by a take that pressed Enter.
static LAST_PASTE: Mutex<Option<(Option<String>, Instant)>> = Mutex::new(None);
/// How soon a take has to come to count as following on from the last.
const FOLLOW_ON: Duration = Duration::from_secs(120);

/// Stop recording, transcribe the take and keep it in History; paste it unless `paste` is off.
fn finish(state: &Shared, engine: &crate::engine::Shared, ahead: Option<Ahead>, recorder: &Recorder, paste: bool, mute: &mut Mute) {
    let samples = recorder.end();
    let secs = samples.len() as f32 / recorder.sample_rate as f32;
    let peak = samples.iter().fold(0f32, |m, x| m.max(x.abs()));
    store::log(&format!("clip {secs:.1}s peak {peak:.3}"));
    if store::load_settings().keep_last_clip {
        store::save_clip(recorder.sample_rate, &samples);
    }
    mute.restore(); // before the sound, so it's heard
    if secs < 0.4 {
        return;
    }
    crate::sound::play(Cue::Stop);
    {
        let mut s = state.lock().unwrap();
        s.phase = Phase::Transcribing;
        s.message = "Writing".into();
        s.level = 0.0;
    }
    let started = Instant::now();
    let ahead = ahead.unwrap_or_else(|| Ahead::new(engine.clone(), recorder.sample_rate, false));
    let raw = ahead.finish(&samples);
    let text = store::apply_dictionary(&raw, &store::load_dictionary());
    if store::is_scratch_that(&text) {
        store::log("scratch that");
        if paste {
            let _ = crate::paste::tap(crate::paste::Z, true);
        }
        return;
    }
    let (text, enter) = match store::press_enter(&text) {
        Some(before) => (before, paste),
        None => (text, false),
    };
    let mut text = store::line_breaks(&text);
    if paste && crate::paste::in_terminal() {
        text = store::drop_full_stop(&text);
    }
    let took = started.elapsed().as_secs_f32();
    store::log(&format!("transcribed in {took:.2}s, {} chars", text.len()));
    // The words above the orb end on what was written, and stay a moment to be read.
    if !text.is_empty() && SHOW_WORDS.load(Ordering::Relaxed) {
        let mut s = state.lock().unwrap();
        s.draft = text.clone();
        s.draft_until = Some(Instant::now() + CAPTION_LINGERS);
    }
    if text.is_empty() && !enter {
        state.lock().unwrap().toast = Some(("Didn't catch that".into(), String::new(), Instant::now()));
    }
    if !text.is_empty() {
        // The app it went into, named only once it's really there.
        let mut went_into = None;
        if paste && crate::paste::nowhere_to_type() {
            store::log("nowhere to paste: held to copy");
            let mut s = state.lock().unwrap();
            s.held = Some((text.clone(), Instant::now()));
            s.draft_until = None;
        } else if paste {
            let app = crate::paste::frontmost_name();
            // Following on from the last take in the same app: a space between them.
            let follows = LAST_PASTE.lock().unwrap().as_ref().is_some_and(|(last, at)| {
                app.is_some() && *last == app && at.elapsed() < FOLLOW_ON
            });
            let starts_with_mark = text.starts_with(|c: char| ".,!?;:)".contains(c));
            let pasted = if follows && !starts_with_mark { format!(" {text}") } else { text.clone() };
            match crate::paste::paste(&pasted) {
                Ok(()) => {
                    store::log("pasted");
                    *LAST_PASTE.lock().unwrap() = (!enter && !text.ends_with('\n')).then(|| (app.clone(), Instant::now()));
                    went_into = app;
                }
                Err(e) => store::log(&format!("paste failed: {e}")),
            }
        }
        let model = Some(state.lock().unwrap().model.name());
        let entry = Entry { at: store::now(), text, secs, took, app: went_into, model };
        store::append_history(&entry);
        state.lock().unwrap().history.push(entry);
    }
    if enter {
        let _ = crate::paste::tap(crate::paste::RETURN, false);
    }
}

pub fn run(state: Shared, cmds: Receiver<Cmd>) {
    {
        let mut s = state.lock().unwrap();
        s.message = "Loading the voice model…".into();
    }
    // The model downloads and loads on its own thread, so the microphone can open
    // (and the welcome window's orb follow your voice) as soon as it's allowed.
    // The welcome window can change the model while it downloads.
    // If it fails (offline, say), choosing a model again in Settings retries.
    let mut loader = Some(Loader::start(&state, state.lock().unwrap().model.clone()));
    let mut queue: Vec<Cmd> = Vec::new();
    let mut recorder: Option<Recorder> = None;
    let mut mic_tried = None;
    let engine = loop {
        while let Ok(cmd) = cmds.try_recv() {
            match cmd {
                Cmd::UseModel(choice) if loader.as_ref().is_none_or(|l| l.choice != choice) => {
                    store::log(&format!("model chosen: {}", choice.name()));
                    choice.save();
                    if let Some(old) = loader.take() {
                        old.cancel();
                    }
                    {
                        let mut s = state.lock().unwrap();
                        s.model = choice.clone();
                        s.progress = None;
                        s.retry = None;
                        s.model_error = None;
                        s.phase = Phase::Loading;
                    }
                    loader = Some(Loader::start(&state, choice));
                }
                Cmd::UseModel(_) => {}
                cmd => queue.push(cmd),
            }
        }
        if recorder.is_none() && mic_tried.is_none_or(|t: Instant| t.elapsed() > MIC_SCAN) && state.lock().unwrap().mic_go {
            mic_tried = Some(Instant::now());
            let mic = state.lock().unwrap().mic.clone();
            recorder = open_mic(&state, mic.as_deref());
            let mut s = state.lock().unwrap();
            if recorder.is_some() && s.phase == Phase::Error && s.model_error.is_none() {
                s.phase = Phase::Loading;
                s.message = "Loading the voice model…".into();
            }
        }
        if let Some(r) = &recorder {
            state.lock().unwrap().level = r.level();
        }
        if recorder.is_some() && loader.as_ref().is_some_and(|l| l.handle.is_finished()) {
            match loader.take().unwrap().join() {
                Ok(engine) => break engine,
                Err(e) => {
                    let choice = state.lock().unwrap().model.clone();
                    fail(&state, e.clone());
                    state.lock().unwrap().model_error = Some((choice, e));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    let mut recorder = recorder.unwrap();
    let engine: crate::engine::Shared = Arc::new(Mutex::new(engine));
    // The take being transcribed as it's recorded.
    let mut ahead: Option<Ahead> = None;
    state.lock().unwrap().model_error = None;
    // A model downloading to take over, while the current one keeps working.
    let mut switch: Option<Loader> = None;
    let ready = |state: &Shared| {
        let mut s = state.lock().unwrap();
        s.phase = Phase::Ready;
        s.message = format!("Hold {} and talk", crate::hotkey::KEY);
        s.level = 0.0;
        s.hands_free = false;
        // Kept if it's the finished text, lingering; a take thrown away goes at once.
        if s.draft_until.is_none_or(|t| t <= Instant::now()) {
            s.draft.clear();
            s.draft_until = None;
        }
    };
    ready(&state);

    let mut recording = false;
    let mut hands_free = false;
    // The key-up that follows the tap ending a hands-free take.
    let mut ignore_up = false;
    let mut pressed_at = Instant::now();
    let mut last_tap: Option<Instant> = None;
    let mut mute = Mute::default();
    MUTE_WHILE_TALKING.store(store::load_settings().mute_while_talking, Ordering::Relaxed);
    WHILE_TALKING.store(while_talking_from(&store::load_settings()), Ordering::Relaxed);
    restore_sound_left_over();
    KEEP_MIC_READY.store(store::load_settings().keep_mic_ready, Ordering::Relaxed);
    SHOW_WORDS.store(store::load_settings().show_words, Ordering::Relaxed);
    // Microphones come and go: a new one is switched to, as other dictation apps do.
    let mut known: Vec<String> = state.lock().unwrap().devices.iter().map(|m| m.name.clone()).collect();
    let mut scanned = Instant::now();
    // With no microphone, one is looked for every couple of seconds.
    let mut mic_tried = Instant::now();
    // A switch Heyra made by itself is said above the dot once it has happened.
    let mut announce = false;
    loop {
        match cmds.recv_timeout(Duration::from_millis(30)) {
            Ok(cmd) => queue.push(cmd),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if !recording && scanned.elapsed() > MIC_SCAN {
            scanned = Instant::now();
            let mics = crate::mics::list();
            let names: Vec<String> = mics.iter().map(|m| m.name.clone()).collect();
            if names != known {
                // Only a mic plugged in by cable takes over; a phone or headphones coming
                // into range don't. An adapter with both: the line-in is where a TING is.
                let added: Vec<&crate::mics::Mic> = mics
                    .iter()
                    .filter(|m| !known.contains(&m.name) && m.kind == crate::mics::Kind::Wired)
                    .collect();
                let pick = added.iter().find(|m| m.name.to_lowercase().contains("line in")).or(added.first());
                if let Some(mic) = pick {
                    store::log(&format!("new microphone: {}", mic.name));
                    announce = true;
                    queue.push(Cmd::SetMic(Some(mic.name.clone())));
                } else if !names.contains(&recorder.device_name) {
                    store::log(&format!("microphone gone: {}", recorder.device_name));
                    announce = true;
                    queue.push(Cmd::SetMic(None));
                }
                known = names;
                state.lock().unwrap().devices = mics;
            }
        }
        if recorder.is_silent() && mic_tried.elapsed() > MIC_SCAN {
            mic_tried = Instant::now();
            if let Some(found) = open_mic(&state, None) {
                recorder = found;
                announce = false;
                state.lock().unwrap().toast = Some(("Using".into(), recorder.device_name.clone(), Instant::now()));
                ready(&state);
            }
        }
        // A TING's squeeze is push-to-talk, like fn; its buttons press Enter and undo.
        for event in recorder.ting_events() {
            store::log(&format!("ting: {event:?}"));
            queue.push(match event {
                TingEvent::Squeeze => Cmd::Key(Key::Down),
                TingEvent::Release => Cmd::Key(Key::Up),
                TingEvent::Bottom => Cmd::Press(crate::paste::RETURN, false),
                TingEvent::Middle => Cmd::Press(crate::paste::Z, true),
            });
            let mut s = state.lock().unwrap();
            if !s.ting_heard {
                s.ting_heard = true;
                s.toast = Some(("Connected".into(), "FX mic".into(), Instant::now()));
            }
        }
        // The level shows in Settings too, so a mic can be checked without talking to an app.
        state.lock().unwrap().level = recorder.level();
        if recording {
            let words = SHOW_WORDS.load(Ordering::Relaxed);
            let take = ahead.get_or_insert_with(|| Ahead::new(engine.clone(), recorder.sample_rate, words));
            take.feed(recorder.len(), |from| recorder.peek(from));
            if words {
                let so_far = take.so_far();
                let mut s = state.lock().unwrap();
                if s.draft != so_far {
                    s.draft = so_far;
                }
            }
            if recorder.seconds() > MAX_TAKE_SECS {
                recording = false;
                ignore_up = !hands_free;
                hands_free = false;
                finish(&state, &engine, ahead.take(), &recorder, true, &mut mute);
                ready(&state);
                continue;
            }
        }
        for cmd in std::mem::take(&mut queue) {
        match cmd {
            Cmd::Press(code, command) => {
                let _ = crate::paste::tap(code, command);
            }
            Cmd::Key(Key::Escape) if recording => {
                recording = false;
                hands_free = false;
                recorder.end();
                ready(&state);
            }
            // A shortcut using the key (fn and an arrow, Ctrl+C) follows straight after it. Later
            // than that it's a stray press, and mustn't throw away what was said: Esc does that.
            Cmd::Key(Key::Cancel) if recording && !hands_free && pressed_at.elapsed() < SHORTCUT => {
                recording = false;
                recorder.end();
                ready(&state);
            }
            cmd @ (Cmd::Discard | Cmd::Finish) if hands_free => {
                recording = false;
                hands_free = false;
                finish(&state, &engine, ahead.take(), &recorder, matches!(cmd, Cmd::Finish), &mut mute);
                ready(&state);
            }
            Cmd::Key(Key::Down) if hands_free => {
                recording = false;
                hands_free = false;
                ignore_up = true;
                finish(&state, &engine, ahead.take(), &recorder, true, &mut mute);
                ready(&state);
            }
            Cmd::Key(Key::Down) if !recording && !DICTATION.load(Ordering::Relaxed) => {}
            // Nothing to hear with yet.
            Cmd::Key(Key::Down) if recorder.is_silent() => {}
            Cmd::Key(Key::Down) if !recording => {
                recorder.set_live(true);
                recording = true;
                pressed_at = Instant::now();
                ahead = None;
                {
                    let mut s = state.lock().unwrap();
                    s.draft.clear();
                    s.draft_until = None;
                }
                recorder.begin();
                // The second tap of a double-tap already heard the first's sound.
                if !last_tap.is_some_and(|t| t.elapsed() < DOUBLE_TAP) {
                    crate::sound::play(Cue::Start);
                }
                let mut s = state.lock().unwrap();
                s.phase = Phase::Listening;
                s.message = "Recording".into();
            }
            Cmd::Key(Key::Up) if ignore_up => ignore_up = false,
            Cmd::Key(Key::Up) if recording && !hands_free => {
                if pressed_at.elapsed() < TAP {
                    if last_tap.take().is_some_and(|t| t.elapsed() < DOUBLE_TAP) {
                        hands_free = true;
                        let mut s = state.lock().unwrap();
                        s.hands_free = true;
                        s.message = format!("Hands-free: tap {} to stop", crate::hotkey::KEY);
                    } else {
                        last_tap = Some(Instant::now());
                        recording = false;
                        recorder.end();
                        ready(&state);
                    }
                    continue;
                }
                recording = false;
                finish(&state, &engine, ahead.take(), &recorder, true, &mut mute);
                ready(&state);
            }
            Cmd::UseModel(choice) => {
                if let Some(old) = switch.take() {
                    old.cancel();
                }
                let mut s = state.lock().unwrap();
                s.model_error = None;
                s.progress = None;
                s.retry = None;
                s.switching = None;
                if choice != s.model {
                    store::log(&format!("switching model to {}", choice.name()));
                    s.switching = Some(choice.clone());
                    drop(s);
                    switch = Some(Loader::start(&state, choice));
                }
            }
            Cmd::SetMic(name) if !recording => {
                drop(recorder);
                store::save_settings(&store::Settings { mic: name.clone(), ..store::load_settings() });
                {
                    let mut s = state.lock().unwrap();
                    s.mic = name.clone();
                    s.ting_heard = false;
                }
                recorder = open_mic(&state, name.as_deref()).unwrap_or_else(Recorder::silent);
                mic_tried = Instant::now();
                // The window keeps saying what's wrong until a microphone turns up.
                if recorder.is_silent() {
                    continue;
                }
                if std::mem::take(&mut announce) {
                    state.lock().unwrap().toast = Some(("Using".into(), recorder.device_name.clone(), Instant::now()));
                }
                ready(&state);
            }
            _ => {}
        }
        }
        // A new model takes over between takes, once it's loaded.
        if !recording && switch.as_ref().is_some_and(|l| l.handle.is_finished()) {
            let loader = switch.take().unwrap();
            let choice = loader.choice.clone();
            let result = loader.join();
            let mut s = state.lock().unwrap();
            s.switching = None;
            s.progress = None;
            s.retry = None;
            match result {
                Ok(new) => {
                    *engine.lock().unwrap_or_else(|e| e.into_inner()) = new;
                    choice.save();
                    s.toast = Some(("Using".into(), choice.name(), Instant::now()));
                    s.model = choice;
                }
                Err(e) => {
                    store::log(&format!("model switch failed: {e}"));
                    s.model_error = Some((choice, e));
                }
            }
        }
        // A tap never mutes; a take that's really talking does.
        let mode = WHILE_TALKING.load(Ordering::Relaxed);
        if recording && mode != 0 && pressed_at.elapsed() > TAP {
            mute.engage(mode);
        } else if !recording {
            mute.restore();
        }
        crate::hotkey::set_taking(recording);
        // Between takes the mic can rest, so macOS's mic light goes out. A plugged-in
        // mic stays open: an FX mic's squeeze is only heard while it's listening.
        let plugged_in = {
            let s = state.lock().unwrap();
            s.ting_heard
                || s.devices.iter().any(|m| m.name == recorder.device_name && m.kind == crate::mics::Kind::Wired)
        };
        let between = DICTATION.load(Ordering::Relaxed) && (plugged_in || KEEP_MIC_READY.load(Ordering::Relaxed));
        recorder.set_live(recording || between);
    }
}
