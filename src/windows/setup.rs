//! First-run checks (Windows). No Accessibility step and no fn key here, and the
//! microphone is taken as allowed: if Windows' privacy settings block it, the
//! recorder says so. A real check is M2, with the welcome steps.

#[derive(Clone, Copy, PartialEq, Default)]
#[allow(dead_code)]
pub enum Mic {
    #[default]
    Unknown,
    Allowed,
    Denied,
}

#[derive(Clone, Copy, Default)]
#[allow(dead_code)]
pub struct Checks {
    pub mic: Mic,
    pub accessibility: bool,
    pub fn_free: bool,
}

pub fn check() -> Checks {
    Checks { mic: Mic::Allowed, accessibility: true, fn_free: true }
}

/// Windows asks for the microphone itself, the first time it's opened.
pub fn request_mic(done: impl Fn(bool) + 'static) {
    done(true);
}

/// Open a page of Windows Settings.
pub fn open_settings(pane: &str) {
    if !pane.is_empty() {
        let _ = std::process::Command::new("explorer.exe").arg(pane).spawn();
    }
}

pub const PANE_MICROPHONE: &str = "ms-settings:privacy-microphone";
/// Windows has no Accessibility step for the keyboard hook.
pub const PANE_ACCESSIBILITY: &str = "";
pub const PANE_KEYBOARD: &str = "ms-settings:typing";
