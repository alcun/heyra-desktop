//! The microphone (Linux) is the one the desktop's sound settings point at: ALSA's own
//! list is dozens of names for the same few. Volume and mute go through PipeWire's wpctl.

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

pub fn list() -> Vec<Mic> {
    Vec::new()
}

pub fn default_name() -> Option<String> {
    cpal::default_host().default_input_device()?.description().ok().map(|n| n.to_string())
}

fn wpctl(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("wpctl").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

const SPEAKERS: &str = "@DEFAULT_AUDIO_SINK@";

/// Mute or unmute the speakers; returns whether they were muted before.
pub fn mute_output(on: bool) -> Option<bool> {
    let was = wpctl(&["get-volume", SPEAKERS])?.contains("[MUTED]");
    wpctl(&["set-mute", SPEAKERS, if on { "1" } else { "0" }])?;
    Some(was)
}

/// "Volume: 0.40" as 0.4.
pub fn output_volume() -> Option<f32> {
    wpctl(&["get-volume", SPEAKERS])?.split_whitespace().nth(1)?.parse().ok()
}

pub fn set_output_volume(volume: f32) -> bool {
    wpctl(&["set-volume", SPEAKERS, &format!("{:.2}", volume.clamp(0.0, 1.0))]).is_some()
}
