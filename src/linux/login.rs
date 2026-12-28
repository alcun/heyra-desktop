//! Open at login (Linux): a desktop file in the autostart folder.

use std::path::PathBuf;

fn file() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
    });
    config.join("autostart/heyra.desktop")
}

pub fn enabled() -> bool {
    file().is_file()
}

pub fn set(on: bool) {
    let file = file();
    let done = if on {
        // An AppImage runs from a mount that changes each time: APPIMAGE is the file itself.
        let Some(exe) = std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok()) else { return };
        let entry = format!("[Desktop Entry]\nType=Application\nName=Heyra\nExec=\"{}\" --background\nTerminal=false\n", exe.display());
        let _ = file.parent().map(std::fs::create_dir_all);
        std::fs::write(&file, entry)
    } else {
        std::fs::remove_file(&file)
    };
    crate::store::log(&format!("open at login {}: {done:?}", if on { "on" } else { "off" }));
}
