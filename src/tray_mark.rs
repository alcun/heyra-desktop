//! What every tray icon shares: the menu's actions and the h mark's pixels.

pub enum Action {
    Open,
    Settings,
    PasteLast,
    UseModel(&'static str),
    Quit,
}

/// The icon's colour while Heyra listens, where there's no orb to show it.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const GOLD: [u8; 3] = [0xd9, 0xa3, 0x66];

pub const SIZE: usize = 36;

/// Three rounded bars, tall-short-tall like an h, as RGBA at 2x.
pub fn mark(colour: [u8; 3]) -> Vec<u8> {
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    // (x centre, half height) for each bar
    let bars = [(10.0f32, 12.0f32), (18.0, 6.0), (26.0, 12.0)];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut a = 0.0f32;
            for (cx, hh) in bars {
                // capsule: width 4.4, rounded ends
                let dx = (px - cx).abs();
                let dy = ((py - 18.0).abs() - (hh - 2.2)).max(0.0);
                let d = (dx * dx + dy * dy).sqrt() - 2.2;
                a = a.max((0.5 - d).clamp(0.0, 1.0));
            }
            let i = (y * SIZE + x) * 4;
            rgba[i..i + 3].copy_from_slice(&colour);
            rgba[i + 3] = (a * 255.0) as u8;
        }
    }
    rgba
}
