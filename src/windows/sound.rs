//! The ticks when a take starts and ends: silent on Windows until M2.

use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
pub enum Cue {
    Start,
    Stop,
}

static ENABLED: AtomicBool = AtomicBool::new(true);

#[allow(dead_code)]
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn play(_cue: Cue) {}
