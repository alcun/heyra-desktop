//! Heyra on Windows: no window or orb yet. It runs in the background with an icon
//! in the notification area, which says what it's doing and has the menu.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MB_ICONERROR, MB_OK, MSG, MessageBoxW, PM_REMOVE, PeekMessageW, TranslateMessage,
};

use crate::tray::{Action, Tray};
use crate::worker::{self, Cmd, Phase};
use crate::{hotkey, login, model, paste, sound, store};

/// Two copies would both hear the key and both paste.
fn already_running() -> bool {
    let name: Vec<u16> = "Local\\Heyra".encode_utf16().chain([0]).collect();
    unsafe {
        let mutex = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        // Kept for the life of the process, so the name stays taken.
        !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS
    }
}

fn alert(text: &str) {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = "Heyra".encode_utf16().chain([0]).collect();
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
}

/// The tray's events arrive as window messages on this thread.
fn pump() {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub fn run(_args: Vec<String>) {
    if already_running() {
        alert("Heyra is already running: it's the icon by the clock.");
        return;
    }
    let state = worker::new_state();
    let settings = store::load_settings();
    sound::set_enabled(settings.sounds);
    // Write the model down now, so the default a first run starts with is still the
    // model on the next launch, as on the Mac.
    if settings.model.is_none() {
        model::Choice::saved().save();
    }
    // First run: start with Windows, which the menu can turn off. As on the Mac.
    if !settings.login_offered {
        login::set(true);
        store::save_settings(&store::Settings { login_offered: true, ..store::load_settings() });
    }
    let (tx, rx) = mpsc::channel::<Cmd>();
    {
        let state = state.clone();
        let tx = tx.clone();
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
    let Some(mut tray) = Tray::new() else {
        alert("Heyra couldn't put its icon in the notification area.");
        return;
    };

    let mut said = String::new();
    let mut held_at: Option<Instant> = None;
    let mut shown_model: Option<Option<&'static str>> = None;
    let mut shown_mics: Option<(Vec<String>, Option<String>)> = None;
    loop {
        pump();
        match tray.poll() {
            Some(Action::Quit) => return,
            Some(Action::Login(on)) => login::set(on),
            Some(Action::Sounds(on)) => {
                sound::set_enabled(on);
                store::save_settings(&store::Settings { sounds: on, ..store::load_settings() });
            }
            Some(Action::Mic(name)) => {
                let _ = tx.send(Cmd::SetMic(name));
                // A click toggles the item's own tick: put the ticks right again.
                shown_mics = None;
            }
            Some(Action::UseModel(id)) => {
                let _ = tx.send(Cmd::UseModel(model::Choice::Listed(id)));
                shown_model = None;
            }
            Some(Action::PasteLast) => {
                let last = state.lock().unwrap().history.last().map(|e| e.text.clone());
                if let Some(text) = last {
                    // Once the menu has closed and the app you were in has focus again.
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(250));
                        let _ = paste::paste(&text);
                    });
                }
            }
            Some(Action::Open | Action::Settings) | None => {}
        }
        let s = state.lock().unwrap();
        let line = match (&s.blocker, s.phase, s.progress) {
            (Some(blocker), _, _) => blocker.clone(),
            (None, Phase::Loading, Some(p)) => format!("Heyra: downloading the voice model, {:.0}%", p * 100.0),
            (None, Phase::Ready, _) => "Heyra: hold right Ctrl and talk".into(),
            (None, Phase::Listening, _) => "Heyra: listening".into(),
            (None, Phase::Transcribing, _) => "Heyra: writing".into(),
            (None, _, _) => format!("Heyra: {}", s.message),
        };
        if line != said {
            tray.set_tooltip(&line);
            said = line;
        }
        // Nowhere to type: there's no copy card yet, so it goes on the clipboard.
        if let Some((text, at)) = s.held.clone()
            && held_at != Some(at)
        {
            held_at = Some(at);
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                let _ = clipboard.set_text(text);
            }
        }
        let mics: Vec<String> = s.devices.iter().map(|m| m.name.clone()).collect();
        let chosen = s.mic.clone();
        let current = match &s.model {
            model::Choice::Listed(id) => Some(*id),
            model::Choice::Folder(_) => None,
        };
        drop(s);
        if shown_mics.as_ref() != Some(&(mics.clone(), chosen.clone())) {
            tray.show_mics(&mics, chosen.as_deref());
            shown_mics = Some((mics, chosen));
        }
        if shown_model != Some(current) {
            tray.show_model(current);
            shown_model = Some(current);
        }
        if worker.is_finished() {
            let message = state.lock().unwrap().message.clone();
            alert(&format!("Heyra stopped: {message}\n\nThe log is in {}", store::dir().join("heyra.log").display()));
            return;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}
