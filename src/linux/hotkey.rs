//! Push-to-talk keys (Linux): hold right Ctrl. Wayland gives no app a global key-up, so
//! this reads the keyboards under /dev/input, which one permission allows (see setup.rs).
//! It only looks for right Ctrl, Esc during a take, and whether another key was pressed.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use evdev::{Device, EventSummary, KeyCode};

#[derive(Debug, Clone, Copy)]
pub enum Key {
    Down,
    Up,
    /// Another key was pressed while the push-to-talk key was held (a Ctrl shortcut): not dictation.
    Cancel,
    /// Esc during a take: throw it away.
    Escape,
}

/// The push-to-talk key, as the person sees it written.
pub const KEY: &str = "right Ctrl";
const HOLD: KeyCode = KeyCode::KEY_RIGHTCTRL;

static TAKING: AtomicBool = AtomicBool::new(false);
static HELD: AtomicBool = AtomicBool::new(false);
static ALLOWED: AtomicBool = AtomicBool::new(false);

pub fn set_taking(on: bool) {
    TAKING.store(on, Ordering::Relaxed);
}

fn is_keyboard(device: &Device) -> bool {
    device.supported_keys().is_some_and(|keys| keys.contains(HOLD)) && device.name() != Some(crate::paste::DEVICE)
}

/// Can Heyra read a keyboard and type? Asked every second until it can, then remembered.
pub fn trusted(_prompt: bool) -> bool {
    if ALLOWED.load(Ordering::Relaxed) {
        return true;
    }
    let ok = std::fs::OpenOptions::new().write(true).open("/dev/uinput").is_ok() && evdev::enumerate().any(|(_, d)| is_keyboard(&d));
    ALLOWED.store(ok, Ordering::Relaxed);
    ok
}

/// Runs forever: a thread for each keyboard, and a look for new ones every two seconds.
pub fn listen(on_key: impl Fn(Key) + Send + Sync + 'static) -> Result<(), String> {
    let on_key: Arc<dyn Fn(Key) + Send + Sync> = Arc::new(on_key);
    // Made now, so the desktop knows this keyboard by the time there's something to paste.
    crate::paste::prepare()?;
    let seen: Arc<Mutex<HashSet<PathBuf>>> = Arc::default();
    loop {
        for entry in std::fs::read_dir("/dev/input").map_err(|e| format!("couldn't look for keyboards: {e}"))?.flatten() {
            let path = entry.path();
            if !entry.file_name().to_string_lossy().starts_with("event") || seen.lock().unwrap().contains(&path) {
                continue;
            }
            // Not allowed yet (it was plugged in a moment ago): looked at again next time.
            let Ok(device) = Device::open(&path) else { continue };
            seen.lock().unwrap().insert(path.clone());
            let (seen, on_key) = (seen.clone(), on_key.clone());
            if is_keyboard(&device) {
                crate::store::log(&format!("keyboard: {}", device.name().unwrap_or("unnamed")));
                std::thread::spawn(move || {
                    watch(device, on_key.as_ref());
                    seen.lock().unwrap().remove(&path);
                });
            }
        }
        // Anything unplugged may come back as something else under the same name.
        seen.lock().unwrap().retain(|p| p.exists());
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// One keyboard, until it's unplugged.
fn watch(mut device: Device, on_key: &(dyn Fn(Key) + Send + Sync)) {
    let mut held_here = false;
    while let Ok(events) = device.fetch_events() {
        for event in events {
            // 1 is down, 0 is up, 2 is a repeat.
            let EventSummary::Key(_, code, value @ (0 | 1)) = event.destructure() else { continue };
            let down = value == 1;
            if code == HOLD {
                held_here = down;
                if HELD.swap(down, Ordering::Relaxed) != down {
                    on_key(if down { Key::Down } else { Key::Up });
                }
            } else if down && code == KeyCode::KEY_ESC && TAKING.load(Ordering::Relaxed) {
                on_key(Key::Escape);
            } else if down && HELD.load(Ordering::Relaxed) {
                on_key(Key::Cancel);
            }
        }
    }
    // Unplugged mid-take: that's letting go.
    if held_here && HELD.swap(false, Ordering::Relaxed) {
        on_key(Key::Up);
    }
}

// Another push-to-talk key, chosen in Settings, is the Mac's only for now.

pub fn set_button(_button: Option<crate::store::Button>) {}

pub fn button() -> Option<crate::store::Button> {
    None
}

pub fn record(_on: bool) {}

pub fn recording() -> bool {
    false
}

pub fn name(_button: crate::store::Button) -> String {
    String::new()
}
