//! Put text into whatever has focus (Windows): clipboard, a real Ctrl+V (or
//! Shift+Insert if that's refused), then the old clipboard back. Takes stay out of
//! Win+V history. Windows won't let it type into an elevated window or an anti-cheat game.

use std::thread::sleep;
use std::time::Duration;

use arboard::SetExtWindows;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VK_CONTROL,
    VK_INSERT, VK_RETURN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId};

pub const RETURN: u16 = VK_RETURN;
pub const Z: u16 = b'Z' as u16;
const V: u16 = b'V' as u16;

/// How long the app gets to read the clipboard before the old one is put back.
const RESTORE_AFTER: Duration = Duration::from_millis(150);

fn key(vk: u16, up: bool) -> INPUT {
    let mut flags = if up { KEYEVENTF_KEYUP } else { 0 };
    if vk == VK_INSERT {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

/// Hold `modifier`, press `vk`, let go. False if Windows refused the keys.
fn chord(modifier: Option<u16>, vk: u16) -> bool {
    let mut inputs = Vec::with_capacity(4);
    inputs.extend(modifier.map(|m| key(m, false)));
    inputs.push(key(vk, false));
    inputs.push(key(vk, true));
    inputs.extend(modifier.map(|m| key(m, true)));
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    sent as usize == inputs.len()
}

/// Press and release one key, with Ctrl held when `command` is set.
pub fn tap(code: u16, command: bool) -> Result<(), String> {
    chord(command.then_some(VK_CONTROL), code).then_some(()).ok_or_else(|| "Windows refused the key".into())
}

/// Terminals where Ctrl+V isn't paste (Git Bash is mintty).
const SHIFT_INSERT: [&str; 3] = ["mintty", "alacritty", "wezterm-gui"];

pub fn paste(text: &str) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    let previous = crate::clipboard::keep(&mut clipboard, ());
    clipboard.set().exclude_from_monitoring().text(text).map_err(|e| e.to_string())?;
    sleep(Duration::from_millis(30));
    let shift_insert = foreground_exe().is_some_and(|exe| SHIFT_INSERT.contains(&exe.to_lowercase().as_str()));
    let sent = (!shift_insert && chord(Some(VK_CONTROL), V)) || chord(Some(VK_SHIFT), VK_INSERT);
    sleep(RESTORE_AFTER);
    crate::clipboard::put_back(&mut clipboard, (), previous);
    sent.then_some(()).ok_or_else(|| "Windows refused the keystrokes".into())
}

/// The window in front's class name.
fn foreground_class() -> Option<String> {
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return None;
    }
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(window, buf.as_mut_ptr(), buf.len() as i32) };
    (len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

/// The program in front, as its file name without .exe ("notepad", "WindowsTerminal").
fn foreground_exe() -> Option<String> {
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let path = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
        path.file_stem().map(|s| s.to_string_lossy().into_owned())
    }
}

/// A paste would go nowhere: nothing has focus, or it's the desktop or the taskbar.
pub fn nowhere_to_type() -> bool {
    match foreground_class() {
        None => true,
        Some(class) => ["Progman", "WorkerW", "Shell_TrayWnd"].contains(&class.as_str()),
    }
}

/// Terminals, where a take is usually a command or a prompt to a coding agent.
const TERMINALS: [&str; 10] = [
    "windowsterminal",
    "openconsole",
    "conhost",
    "wezterm-gui",
    "alacritty",
    "mintty",
    "kitty",
    "warp",
    "tabby",
    "hyper",
];

/// Is the app the text is about to go into a terminal?
pub fn in_terminal() -> bool {
    foreground_class().is_some_and(|c| c == "CASCADIA_HOSTING_WINDOW_CLASS" || c == "ConsoleWindowClass")
        || foreground_exe().is_some_and(|exe| TERMINALS.contains(&exe.to_lowercase().as_str()))
}

/// The name of the app in front.
pub fn frontmost_name() -> Option<String> {
    foreground_exe()
}
