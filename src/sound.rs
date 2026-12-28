//! The soft ticks when a take starts and ends: two tiny sounds made here and
//! played with NSSound on the Mac and PlaySound on Windows (a player on Linux), so there are no sound
//! files to ship.

#![cfg_attr(target_os = "macos", allow(unexpected_cfgs))] // objc 0.2's macros check a cfg this crate doesn't declare

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(target_os = "macos")]
use cocoa::base::id;
#[cfg(target_os = "macos")]
use objc::{class, msg_send, sel, sel_impl};

const RATE: u32 = 44_100;
const VOLUME: f32 = 0.18;

#[derive(Clone, Copy)]
pub enum Cue {
    Start,
    Stop,
}

/// NSSound pointers on the Mac, WAV bytes on Windows, files on Linux: made once and kept for the life of the app.
struct Sounds {
    start: Sound,
    stop: Sound,
}

#[cfg(target_os = "macos")]
type Sound = usize;
#[cfg(windows)]
type Sound = Vec<u8>;
#[cfg(target_os = "linux")]
type Sound = std::path::PathBuf;

static SOUNDS: OnceLock<Sounds> = OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(true);

/// The sounds switch in Settings.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn play(cue: Cue) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let sounds = SOUNDS.get_or_init(|| Sounds {
        start: make(&wav(&thock(440.0, 0.014, 0.12))),
        // A faint tap, then the lower thock just after it.
        stop: make(&wav(&mix(&[(0.0, 0.25, thock(600.0, 0.004, 0.03)), (0.045, 1.0, thock(300.0, 0.02, 0.15))]))),
    });
    play_sound(match cue {
        Cue::Start => &sounds.start,
        Cue::Stop => &sounds.stop,
    });
}

#[cfg(target_os = "macos")]
fn play_sound(sound: &Sound) {
    let sound = *sound as id;
    if sound.is_null() {
        return;
    }
    unsafe {
        let _: () = msg_send![sound, stop];
        let _: () = msg_send![sound, play];
    }
}

/// Asynchronously, from memory: a new cue cuts off one still playing, as on the Mac.
#[cfg(windows)]
fn play_sound(sound: &Sound) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    unsafe { PlaySoundW(sound.as_ptr().cast(), std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
}

/// With whichever player the desktop has.
#[cfg(target_os = "linux")]
fn play_sound(sound: &Sound) {
    let sound = sound.clone();
    std::thread::spawn(move || {
        for player in ["pw-play", "paplay", "aplay"] {
            if std::process::Command::new(player).arg(&sound).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success()) {
                return;
            }
        }
    });
}

/// A felt mallet on hollow wood, kept small: a note with a faint overtone and
/// a sub, a soft low-passed tap at the strike, ringing for `decay` seconds.
fn thock(pitch: f32, decay: f32, secs: f32) -> Vec<f32> {
    // (frequency ratio, loudness, decay as a share of `decay`)
    const MODES: [(f32, f32, f32); 3] = [(1.0, 1.0, 1.0), (2.31, 0.12, 0.4), (0.5, 0.15, 0.9)];
    let mut phases = [0f32; 3];
    let mut noise = 0x2545_f491u32;
    let mut tap = 0f32;
    (0..(RATE as f32 * secs) as usize)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let mut x = 0.0;
            for (phase, &(ratio, gain, share)) in phases.iter_mut().zip(&MODES) {
                *phase += std::f32::consts::TAU * pitch * ratio / RATE as f32;
                x += phase.sin() * gain * (-t / (decay * share)).exp();
            }
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            tap += 0.05 * (noise as f32 / u32::MAX as f32 * 2.0 - 1.0 - tap);
            x += tap * 0.36 * (-t / 0.0015).exp();
            let attack = 0.5 - 0.5 * (std::f32::consts::PI * (t / 0.002).min(1.0)).cos();
            x * attack
        })
        .collect()
}

/// Layer sounds: (start in seconds, loudness, samples).
fn mix(parts: &[(f32, f32, Vec<f32>)]) -> Vec<f32> {
    let at = |start: f32| (start * RATE as f32) as usize;
    let len = parts.iter().map(|(start, _, p)| at(*start) + p.len()).max().unwrap_or(0);
    let mut out = vec![0f32; len];
    for (start, gain, p) in parts {
        for (o, x) in out[at(*start)..].iter_mut().zip(p) {
            *o += x * gain;
        }
    }
    out
}

/// Normalised 16-bit mono WAV bytes.
fn wav(raw: &[f32]) -> Vec<u8> {
    let peak = raw.iter().fold(0f32, |m, x| m.max(x.abs()));
    // NSSound takes a volume; PlaySound plays at full, so the samples are turned down instead.
    #[cfg(target_os = "macos")]
    let gain = 0.9;
    #[cfg(not(target_os = "macos"))]
    let gain = 0.9 * VOLUME;
    let samples = raw.iter().map(|x| (x / peak * gain * i16::MAX as f32) as i16);
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut wav = std::io::Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(&mut wav, spec).expect("wav header");
    for s in samples {
        writer.write_sample(s).expect("wav sample");
    }
    writer.finalize().expect("wav finish");
    wav.into_inner()
}

/// A file, for the player to read.
#[cfg(target_os = "linux")]
fn make(wav: &[u8]) -> Sound {
    let file = crate::store::dir().join(format!("sound-{}.wav", wav.len()));
    let _ = std::fs::write(&file, wav);
    file
}

#[cfg(windows)]
fn make(wav: &[u8]) -> Sound {
    wav.to_vec()
}

#[cfg(target_os = "macos")]
fn make(wav: &[u8]) -> usize {
    unsafe {
        let data: id = msg_send![class!(NSData), alloc];
        let data: id = msg_send![data, initWithBytes: wav.as_ptr() length: wav.len()];
        let sound: id = msg_send![class!(NSSound), alloc];
        let sound: id = msg_send![sound, initWithData: data];
        let _: () = msg_send![data, release];
        if !sound.is_null() {
            let _: () = msg_send![sound, setVolume: VOLUME];
        }
        sound as usize
    }
}
