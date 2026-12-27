//! Push-to-talk keys (Windows): hold right Ctrl. Windows never sees fn, and
//! RegisterHotKey has no key-up, so this is a low-level keyboard hook on its own
//! thread. No permission is needed, but antivirus may look twice at an unsigned one.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RCONTROL};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    SetWindowsHookExW, TranslateMessage, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
};

#[derive(Debug, Clone, Copy)]
pub enum Key {
    Down,
    Up,
    /// Another key was pressed while the push-to-talk key was held (a Ctrl shortcut): not dictation.
    Cancel,
    /// Esc during a take: throw it away.
    Escape,
}

/// The push-to-talk key. Right Ctrl for M1; choosing another is M2.
const HOLD: u32 = VK_RCONTROL as u32;

/// A take is recording, so Esc belongs to Heyra and no other app sees it.
static TAKING: AtomicBool = AtomicBool::new(false);
static HELD: AtomicBool = AtomicBool::new(false);
static ON_KEY: OnceLock<Box<dyn Fn(Key) + Send + Sync>> = OnceLock::new();

pub fn set_taking(on: bool) {
    TAKING.store(on, Ordering::Relaxed);
}

fn send(key: Key) {
    if let Some(on_key) = ON_KEY.get() {
        on_key(key);
    }
}

/// Must stay fast: Windows drops a hook that keeps it waiting. It only flips flags and sends.
unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        // Heyra's own Ctrl+V, and other apps' synthetic keys, aren't the person.
        if info.flags & LLKHF_INJECTED == 0 {
            let down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let vk = info.vkCode;
            if vk == HOLD {
                // Holding a key repeats its key-down: only the change counts.
                if HELD.swap(down, Ordering::Relaxed) != down {
                    send(if down { Key::Down } else { Key::Up });
                }
            } else if down && vk == VK_ESCAPE as u32 && TAKING.load(Ordering::Relaxed) {
                send(Key::Escape);
                return 1; // swallowed
            } else if down && HELD.load(Ordering::Relaxed) {
                send(Key::Cancel);
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// Runs forever on the calling thread, which must pump messages for the hook to be called.
pub fn listen(on_key: impl Fn(Key) + Send + Sync + 'static) -> Result<(), String> {
    ON_KEY.set(Box::new(on_key)).map_err(|_| "the keyboard is already being watched".to_string())?;
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let handle = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), module, 0);
        if handle.is_null() {
            return Err(format!("could not watch the keyboard (error {})", std::io::Error::last_os_error()));
        }
        crate::store::log("keyboard hook running");
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

// The Mac's own push-to-talk button, chosen in Settings: right Ctrl only on Windows for now.

/// No permission is needed to watch the keyboard on Windows.
pub fn trusted(_prompt: bool) -> bool {
    true
}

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

/// The push-to-talk key, as the person sees it written.
pub const KEY: &str = "right Ctrl";
