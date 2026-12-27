//! The microphones (Windows), from cpal. What kind each is, and muting the
//! speakers while talking, are M2: for now every mic counts as built in and
//! the sound is left alone.

use cpal::traits::{DeviceTrait, HostTrait};

#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(dead_code)]
pub enum Kind {
    BuiltIn,
    /// USB and other cables: a plugged-in mic or adapter.
    Wired,
    Bluetooth,
    Other,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Mic {
    pub name: String,
    pub kind: Kind,
}

/// Every device with an input, by the names `Recorder::open` matches.
pub fn list() -> Vec<Mic> {
    let Ok(devices) = cpal::default_host().input_devices() else { return Vec::new() };
    devices
        .filter_map(|d| d.description().ok().map(|n| Mic { name: n.to_string(), kind: Kind::BuiltIn }))
        .collect()
}

/// The input Windows' Sound settings point at.
pub fn default_name() -> Option<String> {
    cpal::default_host().default_input_device()?.description().ok().map(|n| n.to_string())
}

pub fn mute_output(_on: bool) -> Option<bool> {
    None
}

pub fn output_volume() -> Option<f32> {
    None
}

pub fn set_output_volume(_volume: f32) -> bool {
    false
}
