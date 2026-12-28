//! First-run checks (Linux). One permission: reading the keyboard for right Ctrl and
//! typing the paste. It's a udev rule that lets whoever is at this computer do both,
//! written once with the desktop's own password prompt.

#[derive(Clone, Copy, PartialEq, Default)]
#[allow(dead_code)]
pub enum Mic {
    #[default]
    Unknown,
    Allowed,
    Denied,
}

#[derive(Clone, Copy, Default)]
pub struct Checks {
    pub mic: Mic,
    pub accessibility: bool,
    pub fn_free: bool,
}

pub fn check() -> Checks {
    Checks { mic: Mic::Allowed, accessibility: crate::hotkey::trusted(false), fn_free: true }
}

pub fn request_mic(done: impl Fn(bool) + 'static) {
    done(true);
}

pub const PANE_MICROPHONE: &str = "";
pub const PANE_ACCESSIBILITY: &str = "keyboard";
pub const PANE_KEYBOARD: &str = "";

/// Before 73-seat-late.rules, which is what acts on the uaccess tag.
const ALLOW: &str = r#"
cat > /etc/udev/rules.d/70-heyra.rules <<'RULES'
# Heyra: whoever is logged in at this computer can read its keyboards and type.
SUBSYSTEM=="input", KERNEL=="event*", ENV{ID_INPUT_KEYBOARD}=="1", TAG+="uaccess"
KERNEL=="uinput", SUBSYSTEM=="misc", OPTIONS+="static_node=uinput", TAG+="uaccess"
RULES
modprobe uinput
udevadm control --reload
udevadm trigger --action=change --subsystem-match=input
udevadm trigger --action=change --subsystem-match=misc --sysname-match=uinput
"#;

pub fn open_settings(pane: &str) {
    if pane != PANE_ACCESSIBILITY {
        return;
    }
    std::thread::spawn(|| {
        let done = std::process::Command::new("pkexec").args(["/bin/sh", "-c", ALLOW]).status();
        crate::store::log(&format!("keyboard access: {done:?}"));
    });
}
