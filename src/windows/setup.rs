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
