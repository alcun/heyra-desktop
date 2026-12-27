//! Heyra on Windows, M1: no window, orb or tray yet. A console that says what
//! it's doing while right Ctrl is push-to-talk. Close it, or Ctrl+C, to quit.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows_sys::Win32::System::Threading::CreateMutexW;

use crate::worker::{self, Cmd, Phase};
use crate::{hotkey, model, store};

/// Two copies would both hear the key and both paste.
fn already_running() -> bool {
    let name: Vec<u16> = "Local\\Heyra".encode_utf16().chain([0]).collect();
    unsafe {
        let mutex = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        // Kept for the life of the process, so the name stays taken.
        !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS
    }
}

pub fn run(_args: Vec<String>) {
    println!("Heyra {} for Windows: an early build, with no window yet.", env!("CARGO_PKG_VERSION"));
    if already_running() {
        println!("Heyra is already running.");
        return;
    }
    println!("Data and logs: {}", store::dir().display());
    let state = worker::new_state();
    // Write the model down now, so the default a first run starts with is still the
    // model on the next launch, as on the Mac.
    if store::load_settings().model.is_none() {
        model::Choice::saved().save();
    }
    let (tx, rx) = mpsc::channel::<Cmd>();
    {
        let state = state.clone();
        std::thread::spawn(move || {
            if let Err(e) = hotkey::listen(move |key| {
                let _ = tx.send(Cmd::Key(key));
            }) {
                store::log(&format!("error: {e}"));
                state.lock().unwrap().blocker = Some(e);
            }
        });
    }
    let worker = {
        let state = state.clone();
        std::thread::spawn(move || worker::run(state, rx))
    };

    // Say what's happening, once each time it changes.
    let mut said = String::new();
    let mut takes = state.lock().unwrap().history.len();
    let mut held_at: Option<Instant> = None;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let s = state.lock().unwrap();
        let line = match (&s.blocker, s.phase) {
            (Some(blocker), _) => blocker.clone(),
            (None, Phase::Ready) => format!("Ready: hold right Ctrl, talk, let go. Mic: {}", s.mic_in_use),
            (None, Phase::Listening) => "Listening…".into(),
            (None, Phase::Transcribing) => "Writing…".into(),
            (None, _) => s.message.clone(),
        };
        if line != said {
            println!("{line}");
            said = line;
        }
        if s.history.len() > takes {
            takes = s.history.len();
            if let Some(entry) = s.history.last() {
                let into = entry.app.as_deref().map(|a| format!(" into {a}")).unwrap_or_default();
                println!("  {:.1}s of speech, written in {:.2}s{into}", entry.secs, entry.took);
            }
        }
        // Nowhere to type: there's no copy card yet, so it goes on the clipboard.
        if let Some((text, at)) = s.held.clone()
            && held_at != Some(at)
        {
            held_at = Some(at);
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                let _ = clipboard.set_text(text);
                println!("  Nowhere to type: the take is on the clipboard.");
            }
        }
        drop(s);
        if worker.is_finished() {
            println!("Heyra stopped. The log is in {}", store::dir().join("heyra.log").display());
            std::thread::sleep(Duration::from_secs(5));
            return;
        }
    }
}
