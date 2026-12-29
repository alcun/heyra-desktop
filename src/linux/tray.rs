//! The tray icon (Linux), over D-Bus as KDE and most other desktops have it, with the
//! same menu as the Mac's. Stock GNOME has no tray: opening Heyra again shows its window.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, StandardItem, Submenu};
use ksni::{Icon, MenuItem};

pub use super::tray_mark::Action;
use super::tray_mark::{GOLD, SIZE, Switch, mark};

struct Item {
    actions: Sender<Action>,
    model: Option<String>,
    listening: bool,
}

struct Service {
    handle: Handle<Item>,
    actions: Mutex<Receiver<Action>>,
}

/// One icon for the life of the app, though the app loop restarts (see main.rs).
static SERVICE: OnceLock<Option<Service>> = OnceLock::new();

pub struct Tray(&'static Service);

impl ksni::Tray for Item {
    // A click opens Heyra; the menu is on the right button.
    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
        let _ = self.actions.send(Action::Open);
    }

    fn id(&self) -> String {
        "heyra".into()
    }

    fn title(&self) -> String {
        "Heyra: hold right Ctrl and talk".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let mut data = mark(if self.listening { GOLD } else { [255, 255, 255] });
        // RGBA to ARGB.
        data.chunks_exact_mut(4).for_each(|px| px.rotate_right(1));
        vec![Icon { width: SIZE as i32, height: SIZE as i32, data }]
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let item = |label: &str, action: fn() -> Action| -> MenuItem<Self> {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |tray: &mut Self, _token| {
                    let _ = tray.actions.send(action());
                }),
                ..Default::default()
            }
            .into()
        };
        let models = crate::model::ALL
            .iter()
            .map(|m| {
                let id = m.id;
                CheckmarkItem {
                    label: m.name.into(),
                    checked: self.model.as_deref() == Some(id),
                    activate: Box::new(move |tray: &mut Self, _token| {
                        let _ = tray.actions.send(Action::UseModel(id));
                    }),
                    ..Default::default()
                }
                .into()
            })
            .collect();
        // Without the orb's place on this desktop, there's no orb or words to turn off.
        let orb = crate::overlay::UP.load(std::sync::atomic::Ordering::Relaxed);
        let switches = Switch::ALL.into_iter().filter(|s| orb || !matches!(s, Switch::Orb | Switch::Words)).map(|s| {
            CheckmarkItem {
                label: s.name().into(),
                checked: s.on(),
                activate: Box::new(move |tray: &mut Self, _token| {
                    let _ = tray.actions.send(Action::Flip(s));
                }),
                ..Default::default()
            }
            .into()
        });
        let mut menu = vec![item("Open Heyra", || Action::Open), item("Paste last take", || Action::PasteLast), MenuItem::Separator];
        menu.extend(switches);
        menu.extend([
            MenuItem::Separator,
            Submenu { label: "Voice model".into(), submenu: models, ..Default::default() }.into(),
            item("Settings…", || Action::Settings),
            MenuItem::Separator,
            item("Quit Heyra", || Action::Quit),
        ]);
        menu
    }
}

impl Tray {
    pub fn new() -> Option<Self> {
        SERVICE.get_or_init(start).as_ref().map(Self)
    }

    pub fn poll(&self) -> Option<Action> {
        self.0.actions.lock().unwrap().try_recv().ok()
    }

    pub fn show_listening(&self, on: bool) {
        self.0.handle.update(|item| item.listening = on);
    }

    /// Tick what's on: an update reads the menu again.
    pub fn show_switches(&self) {
        self.0.handle.update(|_| ());
    }

    pub fn show_model(&self, current: Option<&str>) {
        let current = current.map(str::to_string);
        self.0.handle.update(|item| item.model = current);
    }
}

fn start() -> Option<Service> {
    let (tx, rx) = channel();
    let item = Item { actions: tx, model: None, listening: false };
    // At login the desktop's tray can start after Heyra: wait for it.
    let handle = item.assume_sni_available(true).spawn().map_err(|e| crate::store::log(&format!("tray: {e}"))).ok()?;
    Some(Service { handle, actions: Mutex::new(rx) })
}
