//! The menu bar icon: Heyra lives here, not in the Dock. On Windows, the
//! notification area icon, with the same menu.

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub use super::tray_mark::Action;
use super::tray_mark::{SIZE, Switch, mark};

pub struct Tray {
    _icon: TrayIcon,
    open: MenuItem,
    settings: MenuItem,
    paste_last: MenuItem,
    /// Voice model: one tick per listed model.
    models: Vec<(&'static str, CheckMenuItem)>,
    switches: [CheckMenuItem; 4],
    quit: MenuItem,
}

/// The mark, in one colour: white on the taskbar; the Mac draws it as a template in its own.
fn icon(colour: [u8; 3]) -> Icon {
    Icon::from_rgba(mark(colour), SIZE as u32, SIZE as u32).expect("icon")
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
        let switches = Switch::ALL.map(|s| CheckMenuItem::new(s.name(), true, s.on(), None));
        let menu = Menu::new();
        menu.append_items(&[&open, &paste_last, &PredefinedMenuItem::separator()]).ok()?;
        for item in &switches {
            menu.append(item).ok()?;
        }
        menu.append_items(&[&PredefinedMenuItem::separator(), &voice, &settings, &PredefinedMenuItem::separator(), &quit]).ok()?;
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(if cfg!(windows) { "Heyra: hold right Ctrl and talk" } else { "Heyra: hold fn and talk" });
        #[cfg(target_os = "macos")]
        let icon = icon.with_icon_templated(self::icon([0, 0, 0]));
        #[cfg(windows)]
        let icon = icon.with_icon(self::icon([255, 255, 255]));
        let icon = icon.build().ok()?;
        Some(Self { _icon: icon, open, settings, paste_last, models, switches, quit })
    }

    pub fn poll(&self) -> Option<Action> {
        let event = MenuEvent::receiver().try_recv().ok()?;
        if event.id == *self.open.id() {
            Some(Action::Open)
        } else if event.id == *self.settings.id() {
            Some(Action::Settings)
        } else if event.id == *self.paste_last.id() {
            Some(Action::PasteLast)
        } else if event.id == *self.quit.id() {
            Some(Action::Quit)
        } else if let Some(i) = self.switches.iter().position(|item| event.id == *item.id()) {
            Some(Action::Flip(Switch::ALL[i]))
        } else {
            self.models.iter().find(|(_, item)| event.id == *item.id()).map(|(id, _)| Action::UseModel(id))
        }
    }

    /// Windows, until it has the orb: the icon turns gold while Heyra is listening.
    #[cfg(windows)]
    pub fn show_listening(&self, on: bool) {
        let _ = self._icon.set_icon(Some(icon(if on { super::tray_mark::GOLD } else { [255, 255, 255] })));
    }

    /// Tick what's on.
    pub fn show_switches(&self) {
        for (switch, item) in Switch::ALL.iter().zip(&self.switches) {
            item.set_checked(switch.on());
        }
    }

    /// Tick the model in use (none for a folder of your own).
    pub fn show_model(&self, current: Option<&str>) {
        for (id, item) in &self.models {
            item.set_checked(current == Some(*id));
        }
    }
}
