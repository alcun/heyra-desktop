//! Put text into whatever has focus (Linux): clipboard, Shift+Insert from a virtual
//! keyboard, then the old clipboard back. Shift+Insert rather than Ctrl+V because it
//! pastes in terminals too, and Wayland won't say which app is in front. Some apps take
//! it from the clipboard and some from the selection, so the text goes on both.

use std::sync::Mutex;
use std::thread::sleep;
use std::time::Duration;

use arboard::{Clipboard, GetExtLinux, LinuxClipboardKind, SetExtLinux};
use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode};

/// The virtual keyboard's name, so hotkey.rs doesn't listen to it.
pub const DEVICE: &str = "Heyra virtual keyboard";

pub const RETURN: u16 = KeyCode::KEY_ENTER.0;
pub const Z: u16 = KeyCode::KEY_Z.0;

/// How long the app gets to read the clipboard before the old one is put back.
const RESTORE_AFTER: Duration = Duration::from_millis(250);

static KEYBOARD: Mutex<Option<VirtualDevice>> = Mutex::new(None);
/// Kept open: on Linux the program that copied serves the clipboard.
static CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);

/// Make the virtual keyboard, if it isn't there yet.
pub fn prepare() -> Result<(), String> {
    let mut keyboard = KEYBOARD.lock().unwrap();
    if keyboard.is_none() {
        let keys: AttributeSet<KeyCode> =
            [KeyCode::KEY_LEFTCTRL, KeyCode::KEY_LEFTSHIFT, KeyCode::KEY_INSERT, KeyCode::KEY_ENTER, KeyCode::KEY_Z].into_iter().collect();
        let made = VirtualDevice::builder().and_then(|b| b.name(DEVICE).with_keys(&keys)).and_then(|b| b.build());
        *keyboard = Some(made.map_err(|e| format!("couldn't make a keyboard to type with: {e}"))?);
    }
    Ok(())
}

/// Hold `modifier`, press `code`, let go, with time between for the desktop to keep up.
fn chord(modifier: Option<KeyCode>, code: u16) -> Result<(), String> {
    prepare()?;
    let mut keyboard = KEYBOARD.lock().unwrap();
    let keyboard = keyboard.as_mut().ok_or("no keyboard to type with")?;
    let mut steps = Vec::new();
    steps.extend(modifier.map(|m| (m.0, 1)));
    steps.push((code, 1));
    steps.push((code, 0));
    steps.extend(modifier.map(|m| (m.0, 0)));
    for (code, value) in steps {
        keyboard.emit(&[InputEvent::new(EventType::KEY.0, code, value)]).map_err(|e| format!("couldn't type: {e}"))?;
        sleep(Duration::from_millis(5));
    }
    Ok(())
}

/// Press and release one key, with Ctrl held when `command` is set.
pub fn tap(code: u16, command: bool) -> Result<(), String> {
    chord(command.then_some(KeyCode::KEY_LEFTCTRL), code)
}

pub fn paste(text: &str) -> Result<(), String> {
    let mut clipboard = CLIPBOARD.lock().unwrap();
    if clipboard.is_none() {
        *clipboard = Some(Clipboard::new().map_err(|e| e.to_string())?);
    }
    let clipboard = clipboard.as_mut().ok_or("no clipboard")?;
    let previous = clipboard.get().clipboard(LinuxClipboardKind::Clipboard).text().ok();
    let selected = clipboard.get().clipboard(LinuxClipboardKind::Primary).text().ok();
    clipboard.set().clipboard(LinuxClipboardKind::Clipboard).exclude_from_history().text(text).map_err(|e| e.to_string())?;
    // Not every desktop has a selection clipboard.
    let _ = clipboard.set().clipboard(LinuxClipboardKind::Primary).exclude_from_history().text(text);
    sleep(Duration::from_millis(50));
    let sent = chord(Some(KeyCode::KEY_LEFTSHIFT), KeyCode::KEY_INSERT.0);
    sleep(RESTORE_AFTER);
    if let Some(previous) = previous {
        let _ = clipboard.set().clipboard(LinuxClipboardKind::Clipboard).exclude_from_history().text(previous);
    }
    if let Some(selected) = selected {
        let _ = clipboard.set().clipboard(LinuxClipboardKind::Primary).exclude_from_history().text(selected);
    }
    sent
}

// Wayland doesn't tell apps what's in front.

pub fn nowhere_to_type() -> bool {
    false
}

pub fn in_terminal() -> bool {
    false
}

pub fn frontmost_name() -> Option<String> {
    None
}
