//! The menu bar icon: Heyra lives here, not in the Dock. On Windows it's the
//! notification area icon, without Open and Settings until there's a window.

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub struct Tray {
    _icon: TrayIcon,
    #[cfg_attr(windows, allow(dead_code))]
    open: MenuItem,
    #[cfg_attr(windows, allow(dead_code))]
    settings: MenuItem,
    paste_last: MenuItem,
    /// Windows: start Heyra when you sign in.
    #[cfg(windows)]
    login: CheckMenuItem,
    /// Windows, until Settings comes: the sounds switch and the microphone list.
    #[cfg(windows)]
    sounds: CheckMenuItem,
    #[cfg(windows)]
    mic_menu: Submenu,
    /// None is the Windows default input.
    #[cfg(windows)]
    mics: Vec<(Option<String>, CheckMenuItem)>,
    /// Voice model: one tick per listed model.
    models: Vec<(&'static str, CheckMenuItem)>,
    quit: MenuItem,
}

pub enum Action {
    #[cfg_attr(windows, allow(dead_code))]
    Open,
    #[cfg_attr(windows, allow(dead_code))]
    Settings,
    PasteLast,
    UseModel(&'static str),
    /// Start with Windows turned on or off.
    #[cfg(windows)]
    Login(bool),
    #[cfg(windows)]
    Sounds(bool),
    /// None for the Windows default.
    #[cfg(windows)]
    Mic(Option<String>),
    Quit,
}

/// A small gauge mark: three rounded bars, tall-short-tall like an h, drawn at 2x for a crisp template icon.
fn mark() -> Icon {
    const S: usize = 36;
    let mut rgba = vec![0u8; S * S * 4];
    // (x centre, half height) for each bar
    let bars = [(10.0f32, 12.0f32), (18.0, 6.0), (26.0, 12.0)];
    for y in 0..S {
        for x in 0..S {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut a = 0.0f32;
            for (cx, hh) in bars {
                // capsule: width 4.4, rounded ends
                let dx = (px - cx).abs();
                let dy = ((py - 18.0).abs() - (hh - 2.2)).max(0.0);
                let d = (dx * dx + dy * dy).sqrt() - 2.2;
                a = a.max((0.5 - d).clamp(0.0, 1.0));
            }
            let i = (y * S + x) * 4;
            // White on the taskbar; the Mac draws it as a template in its own colour.
            #[cfg(windows)]
            rgba[i..i + 3].fill(255);
            rgba[i + 3] = (a * 255.0) as u8;
        }
    }
    Icon::from_rgba(rgba, S as u32, S as u32).expect("icon")
}

impl Tray {
    pub fn new() -> Option<Self> {
        let open = MenuItem::new("Open Heyra", true, None);
        let settings = MenuItem::new("Settings…", true, None);
        let paste_last = MenuItem::new("Paste last take", true, None);
        let quit = MenuItem::new("Quit Heyra", true, None);
        let voice = Submenu::new("Voice model", true);
        let models: Vec<(&'static str, CheckMenuItem)> =
            crate::model::ALL.iter().map(|m| (m.id, CheckMenuItem::new(m.name, true, false, None))).collect();
        for (_, item) in &models {
            voice.append(item).ok()?;
        }
        let menu = Menu::new();
        #[cfg(target_os = "macos")]
        let icon = {
            menu.append_items(&[&open, &paste_last, &voice, &settings, &PredefinedMenuItem::separator(), &quit]).ok()?;
            TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_icon_templated(mark())
                .with_tooltip("Heyra: hold fn and talk")
                .build()
                .ok()?
        };
        #[cfg(windows)]
        let login = CheckMenuItem::new("Start with Windows", true, crate::login::enabled(), None);
        #[cfg(windows)]
        let sounds = CheckMenuItem::new("Sounds", true, crate::sound::enabled(), None);
        #[cfg(windows)]
        let mic_menu = Submenu::new("Microphone", true);
        #[cfg(windows)]
        let icon = {
            menu.append_items(&[&paste_last, &mic_menu, &voice, &sounds, &login, &PredefinedMenuItem::separator(), &quit]).ok()?;
            TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_icon(mark())
                .with_tooltip("Heyra: starting")
                .build()
                .ok()?
        };
        Some(Self {
            _icon: icon,
            open,
            settings,
            paste_last,
            #[cfg(windows)]
            login,
            #[cfg(windows)]
            sounds,
            #[cfg(windows)]
            mic_menu,
            #[cfg(windows)]
            mics: Vec::new(),
            models,
            quit,
        })
    }

    pub fn poll(&self) -> Option<Action> {
        let event = MenuEvent::receiver().try_recv().ok()?;
        #[cfg(windows)]
        if event.id == *self.login.id() {
            return Some(Action::Login(self.login.is_checked()));
        }
        #[cfg(windows)]
        if event.id == *self.sounds.id() {
            return Some(Action::Sounds(self.sounds.is_checked()));
        }
        #[cfg(windows)]
        if let Some((name, _)) = self.mics.iter().find(|(_, item)| event.id == *item.id()) {
            return Some(Action::Mic(name.clone()));
        }
        if event.id == *self.open.id() {
            Some(Action::Open)
        } else if event.id == *self.settings.id() {
            Some(Action::Settings)
        } else if event.id == *self.paste_last.id() {
            Some(Action::PasteLast)
        } else if event.id == *self.quit.id() {
            Some(Action::Quit)
        } else {
            self.models.iter().find(|(_, item)| event.id == *item.id()).map(|(id, _)| Action::UseModel(id))
        }
    }

    /// Tick the model in use (none for a folder of your own).
    pub fn show_model(&self, current: Option<&str>) {
        for (id, item) in &self.models {
            item.set_checked(current == Some(*id));
        }
    }

    /// The microphones, rebuilt when the list changes, with a tick on the one chosen.
    #[cfg(windows)]
    pub fn show_mics(&mut self, names: &[String], chosen: Option<&str>) {
        let listed: Vec<Option<String>> = self.mics.iter().map(|(n, _)| n.clone()).collect();
        let wanted: Vec<Option<String>> = std::iter::once(None).chain(names.iter().cloned().map(Some)).collect();
        if listed != wanted {
            for (_, item) in self.mics.drain(..) {
                let _ = self.mic_menu.remove(&item);
            }
            for name in wanted {
                let label = name.clone().unwrap_or_else(|| "Windows default".into());
                let item = CheckMenuItem::new(label, true, false, None);
                let _ = self.mic_menu.append(&item);
                self.mics.push((name, item));
            }
        }
        for (name, item) in &self.mics {
            item.set_checked(name.as_deref() == chosen);
        }
    }

    /// What Heyra is doing, shown when the pointer rests on the icon.
    #[cfg(windows)]
    pub fn set_tooltip(&self, text: &str) {
        let _ = self._icon.set_tooltip(Some(text));
    }
}
