//! What floats over the desktop on Linux: the dot, the orb, the words, toasts and the
//! hands-free buttons, as the Mac shows them (see ui.rs for those). No copy card: Wayland
//! doesn't say when there's nowhere to type.
//!
//! GPUI can't place a window over others on Wayland, so this draws one see-through surface
//! of its own with the layer-shell protocol, which KDE, COSMIC, Sway and Hyprland have.
//! GNOME doesn't: there, the tray icon shows Heyra listening. It runs on its own thread and
//! only reads the shared state, so nothing here can hold up a take.

use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use cosmic_text::{Attrs, Buffer, Color as Ink, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};
use tiny_skia::{Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, PremultipliedColorU8, SpreadMode, Stroke, Transform};
use wayland_client::globals::{Global, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer, wl_compositor, wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

use crate::gpu_orb::{Gpu, Motion, ORB_ON, ORB_TOP};
use crate::ui::{CREAM, GOLD, GROUND, HAIR, SANS, SLATE};
use crate::worker::{Cmd, Phase, Shared};

/// The overlay is up: Settings shows its choices.
pub static UP: AtomicBool = AtomicBool::new(false);

/// The screens it can go on, by name.
static SCREENS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The screens the orb can go on. Wayland doesn't say which is the main one, so the first
/// choice leaves it to the desktop.
pub fn screens() -> Vec<String> {
    [vec!["Automatic".to_string()], SCREENS.lock().unwrap().clone()].concat()
}

/// The surface, in points: room for two lines of words above the orb.
const WIDTH: f32 = 640.;
const HEIGHT: f32 = 330.;
/// The orb's square.
const ORB: f32 = 120.;
/// From the screen's edge (or the panel's) to the orb's centre.
const FROM_EDGE: f32 = 78.;
/// Sixty a second.
const FRAME: Duration = Duration::from_millis(16);

pub fn start(state: Shared, tx: Sender<Cmd>) {
    std::thread::spawn(move || {
        loop {
            let ran = run(&state, &tx);
            UP.store(false, Ordering::Relaxed);
            match ran {
                // Another screen was chosen, or the one chosen is back.
                Ok(End::Moved) => {}
                // The screen it was on has gone: open on another.
                Ok(End::Closed) => std::thread::sleep(Duration::from_secs(1)),
                Err(e) => return crate::store::log(&format!("orb: {e}")),
            }
        }
    });
}

/// Why the surface came down.
enum End {
    Moved,
    Closed,
}

#[derive(Clone, Copy, PartialEq)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn around(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x: x - w / 2., y: y - h / 2., w, h }
    }

    fn has(&self, (x, y): (f64, f64)) -> bool {
        let (x, y) = (x as f32, y as f32);
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// What a click on part of it does.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Open,
    Discard,
    Finish,
    HideWords,
}

/// The cards to show. Drawn again only when this changes.
#[derive(Clone, Default, PartialEq)]
struct Cards {
    top: bool,
    words: String,
    toast: Option<(String, String)>,
    /// The toast sits above the whole orb, not just the dot.
    toast_high: bool,
    tip: bool,
    buttons: bool,
    /// What the pointer is on.
    over: Option<Does>,
}

impl Cards {
    fn any(&self) -> bool {
        !self.words.is_empty() || self.toast.is_some() || self.tip || self.buttons
    }
}

/// A screen.
struct Screen {
    output: wl_output::WlOutput,
    /// "DP-1, DELL U2720Q".
    connector: String,
    model: String,
    scale: u32,
}

impl Screen {
    fn name(&self) -> String {
        if self.model.is_empty() { self.connector.clone() } else { format!("{}, {}", self.connector, self.model) }
    }
}

#[derive(Default)]
struct Wayland {
    /// By the number the compositor announced each as.
    screens: std::collections::BTreeMap<u32, Screen>,
    /// Closed by the compositor: its screen went away.
    closed: bool,
    configured: bool,
    scale: u32,
    pointer: Option<wl_pointer::WlPointer>,
    shapes: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    at: Option<(f64, f64)>,
    clicked: Option<(f64, f64)>,
}

impl Wayland {
    fn add_screen(&mut self, registry: &wl_registry::WlRegistry, global: &Global, qh: &QueueHandle<Self>) {
        if global.interface == "wl_output" && global.version >= 2 {
            let output = registry.bind(global.name, global.version.min(4), qh, global.name);
            self.screens.insert(global.name, Screen { output, connector: String::new(), model: String::new(), scale: 1 });
        }
    }

    /// The chosen screen, if there is one and it's plugged in.
    fn chosen(&self) -> Option<u32> {
        let name = crate::screens::chosen()?;
        self.screens.iter().find(|(_, s)| s.name() == name).map(|(id, _)| *id)
    }

    fn publish(&self) {
        *SCREENS.lock().unwrap() = self.screens.values().filter(|s| !s.connector.is_empty()).map(Screen::name).collect();
    }
}

fn run(state: &Shared, tx: &Sender<Cmd>) -> Result<End, String> {
    let why = |e: &dyn std::fmt::Display| e.to_string();
    let connection = Connection::connect_to_env().map_err(|_| "no Wayland here, so the tray icon shows Heyra listening")?;
    let (globals, mut queue) = registry_queue_init::<Wayland>(&connection).map_err(|e| why(&e))?;
    let qh = queue.handle();
    let shell: zwlr_layer_shell_v1::ZwlrLayerShellV1 =
        globals.bind(&qh, 1..=4, ()).map_err(|_| "this desktop has no place for it, so the tray icon shows Heyra listening")?;
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=6, ()).map_err(|e| why(&e))?;
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).map_err(|e| why(&e))?;
    let _seat: Option<wl_seat::WlSeat> = globals.bind(&qh, 1..=7, ()).ok();
    let gpu = Gpu::new()?;

    let mut wl = Wayland { scale: 1, shapes: globals.bind(&qh, 1..=1, ()).ok(), ..Default::default() };
    for global in globals.contents().clone_list() {
        wl.add_screen(globals.registry(), &global, &qh);
    }
    queue.roundtrip(&mut wl).map_err(|e| why(&e))?;
    wl.publish();
    let on = wl.chosen();
    let screen = on.map(|id| &wl.screens[&id]);
    // Older compositors don't tell a surface its scale: go by the screens' then.
    if compositor.version() < 6 {
        wl.scale = screen.map(|s| s.scale).or(wl.screens.values().map(|s| s.scale).max()).unwrap_or(1);
    }
    let surface = compositor.create_surface(&qh, ());
    let layer = shell.get_layer_surface(&surface, screen.map(|s| &s.output), zwlr_layer_shell_v1::Layer::Top, "heyra".into(), &qh, ());
    layer.set_size(WIDTH as u32, HEIGHT as u32);
    layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
    let anchor = |top: bool| if top { zwlr_layer_surface_v1::Anchor::Top } else { zwlr_layer_surface_v1::Anchor::Bottom };
    let mut top = ORB_TOP.load(Ordering::Relaxed);
    layer.set_anchor(anchor(top));
    let nowhere = compositor.create_region(&qh, ());
    surface.set_input_region(Some(&nowhere));
    surface.commit();
    while !wl.configured {
        queue.blocking_dispatch(&mut wl).map_err(|e| why(&e))?;
        if wl.closed {
            return Ok(End::Closed);
        }
    }
    UP.store(true, Ordering::Relaxed);

    let mut art = Artist::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut scale = 0;
    let mut motion = Motion::new(crate::IDLE_SCALE);
    let mut last = Instant::now();
    let mut drawn = Instant::now();
    let mut hover_since: Option<Instant> = None;
    // The cards as last drawn, their picture, and how far they've faded in.
    let mut cards = Cards::default();
    let mut picture: Option<Pixmap> = None;
    let mut shown = 0f32;
    let mut areas: Vec<(Rect, Does)> = Vec::new();
    // At rest nothing moves, so it's drawn once and left alone.
    let mut rested = false;
    let mut hidden = false;
    let mut bare = false;

    loop {
        // Wait for the compositor or the next frame, whichever is first.
        queue.dispatch_pending(&mut wl).map_err(|e| why(&e))?;
        queue.flush().map_err(|e| why(&e))?;
        if let Some(read) = queue.prepare_read() {
            let mut fd = libc::pollfd { fd: read.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
            let wait = if rested { 50 } else { FRAME.saturating_sub(drawn.elapsed()).as_millis() as i32 };
            if unsafe { libc::poll(&mut fd, 1, wait) } > 0 {
                read.read().map_err(|e| why(&e))?;
            }
        }
        queue.dispatch_pending(&mut wl).map_err(|e| why(&e))?;
        if wl.closed {
            return Ok(End::Closed);
        }
        if wl.chosen() != on {
            return Ok(End::Moved);
        }

        // What's under the pointer, and what was clicked.
        let find = |at: Option<(f64, f64)>, areas: &[(Rect, Does)]| at.and_then(|at| areas.iter().find(|(r, _)| r.has(at)).map(|(_, does)| *does));
        if let Some(does) = find(wl.clicked.take(), &areas) {
            match does {
                Does::Open => drop(std::fs::write(crate::open_request(), "")),
                Does::Discard => drop(tx.send(Cmd::Discard)),
                Does::Finish => drop(tx.send(Cmd::Finish)),
                Does::HideWords => crate::hide_words(state),
            }
        }
        let over = find(wl.at, &areas);
        // The compositor's replies wake it early.
        if !rested && drawn.elapsed() < FRAME {
            continue;
        }

        let now_top = ORB_TOP.load(Ordering::Relaxed);
        if now_top != top {
            top = now_top;
            layer.set_anchor(anchor(top));
            rested = false;
        }
        if wl.scale != scale {
            scale = wl.scale;
            surface.set_buffer_scale(scale as i32);
            frames = (0..3).map(|_| Frame::new(&shm, &qh, scale)).collect::<Result<_, _>>()?;
            picture = None;
            rested = false;
        }

        let hovering = over == Some(Does::Open);
        if !hovering {
            hover_since = None;
        } else if hover_since.is_none() {
            hover_since = Some(Instant::now());
        }
        let (phase, level, next) = {
            let s = state.lock().unwrap();
            let talking = matches!(s.phase, Phase::Listening | Phase::Transcribing) || s.draft_until.is_some_and(|t| t > Instant::now());
            let toast = s.toast.as_ref().filter(|(_, _, at)| at.elapsed() < crate::TOAST_FOR).map(|(lead, text, _)| (lead.clone(), text.clone()));
            let next = Cards {
                top,
                words: if talking { s.draft.clone() } else { String::new() },
                toast_high: toast.is_some() && s.phase != Phase::Ready,
                tip: toast.is_none() && hover_since.is_some_and(|t| t.elapsed() > crate::HOVER_TIP_AFTER),
                toast,
                buttons: s.hands_free && ORB_ON.load(Ordering::Relaxed),
                over: over.filter(|o| *o != Does::Open),
            };
            (s.phase, s.level, next)
        };

        let away = matches!(phase, Phase::Loading | Phase::Error);
        if away && hidden {
            continue;
        }
        // Turned off, there's no orb, but still the words and toasts.
        let now_bare = !crate::orb_shows(phase);
        if now_bare != bare {
            bare = now_bare;
            rested = false;
        }
        let (listening, writing) = (phase == Phase::Listening, phase == Phase::Transcribing);
        let active = listening || writing;
        let dt = last.elapsed().as_secs_f32().min(0.1);
        last = Instant::now();
        let size = if active { 1.0 } else if hovering { crate::HOVER_SCALE } else { crate::IDLE_SCALE };
        motion.step(dt, listening, writing, hovering, level, size);

        // The last cards stay while they fade out.
        let showing = next.any() && !away;
        shown = if showing { (shown + dt / 0.2).min(1.) } else { (shown - dt / 0.2).max(0.) };
        let redraw = (showing && next != cards) || (picture.is_none() && next.any());
        let settled = !active && !hovering && (motion.scale - crate::IDLE_SCALE).abs() < 0.002 && shown == if showing { 1. } else { 0. };
        if settled && rested && !redraw && away == hidden {
            continue;
        }
        let Some(frame) = frames.iter_mut().find(|f| f.free()) else { continue };
        let centre = (WIDTH / 2., if top { FROM_EDGE } else { HEIGHT - FROM_EDGE });
        if redraw {
            picture = Some(art.cards(&next, centre, scale as f32));
            cards = next;
        }
        // Clicks land only on what takes them; the rest falls through to the app below.
        let mut takes: Vec<(Rect, Does)> = Vec::new();
        if showing {
            takes.extend(&art.areas);
        }
        if phase == Phase::Ready && !bare {
            takes.push((Rect::around(centre.0, centre.1, 26., 26.), Does::Open));
        }
        if takes != areas {
            areas = takes;
            let region = compositor.create_region(&qh, ());
            for (r, _) in &areas {
                region.add(r.x as i32, r.y as i32, r.w.ceil() as i32, r.h.ceil() as i32);
            }
            surface.set_input_region(Some(&region));
            region.destroy();
        }
        let orb = if away || bare {
            None
        } else {
            let pixels = (ORB * scale as f32) as u64;
            let mut u = motion.uniforms();
            u.res = [pixels as f32; 2];
            Some((gpu.snapshot(pixels, &u), pixels as usize, centre))
        };
        frame.compose(orb, picture.as_ref().filter(|_| shown > 0.), 1. - (1. - shown).powi(3), scale as f32);
        surface.attach(Some(&frame.buffer), 0, 0);
        surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        surface.commit();
        frame.busy.store(true, Ordering::Relaxed);
        drawn = last;
        rested = settled;
        hidden = away;
    }
}

/// One picture shared with the compositor.
struct Frame {
    buffer: wl_buffer::WlBuffer,
    /// The compositor is still showing it.
    busy: std::sync::Arc<AtomicBool>,
    pixels: *mut u8,
    size: usize,
    width: usize,
}

impl Frame {
    fn new(shm: &wl_shm::WlShm, qh: &QueueHandle<Wayland>, scale: u32) -> Result<Self, String> {
        let (width, height) = (WIDTH as usize * scale as usize, HEIGHT as usize * scale as usize);
        let size = width * height * 4;
        let failed = |_| std::io::Error::last_os_error().to_string();
        let fd = unsafe { libc::memfd_create(c"heyra-orb".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(failed(()));
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        if unsafe { libc::ftruncate(fd.as_raw_fd(), size as libc::off_t) } != 0 {
            return Err(failed(()));
        }
        let pixels = unsafe { libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0) };
        if pixels == libc::MAP_FAILED {
            return Err(failed(()));
        }
        let pool = shm.create_pool(fd.as_fd(), size as i32, qh, ());
        let busy = std::sync::Arc::new(AtomicBool::new(false));
        let buffer = pool.create_buffer(0, width as i32, height as i32, width as i32 * 4, wl_shm::Format::Argb8888, qh, busy.clone());
        pool.destroy();
        Ok(Self { buffer, busy, pixels: pixels as *mut u8, size, width })
    }

    fn free(&self) -> bool {
        !self.busy.load(Ordering::Relaxed)
    }

    /// The orb, with the cards over it.
    fn compose(&mut self, orb: Option<(Vec<u8>, usize, (f32, f32))>, cards: Option<&Pixmap>, alpha: f32, scale: f32) {
        let out = unsafe { std::slice::from_raw_parts_mut(self.pixels, self.size) };
        out.fill(0);
        if let Some((orb, side, (x, y))) = orb {
            let left = ((x - ORB / 2.) * scale) as usize;
            let top = ((y - ORB / 2.) * scale) as usize;
            for row in 0..side {
                let at = ((top + row) * self.width + left) * 4;
                out[at..at + side * 4].copy_from_slice(&orb[row * side * 4..][..side * 4]);
            }
        }
        let Some(cards) = cards else { return };
        let alpha = (alpha * 256.) as u32;
        for (o, c) in out.chunks_exact_mut(4).zip(cards.data().chunks_exact(4)) {
            if c[3] == 0 {
                continue;
            }
            // Premultiplied RGBA over premultiplied BGRA.
            let c = [c[2], c[1], c[0], c[3]].map(|v| v as u32 * alpha >> 8);
            for (o, v) in o.iter_mut().zip(c) {
                *o = (v + *o as u32 * (255 - c[3]) / 255).min(255) as u8;
            }
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.buffer.destroy();
        unsafe { libc::munmap(self.pixels as *mut _, self.size) };
    }
}

fn color(rgb: u32, a: f32) -> Color {
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, (a * 255.) as u8)
}

fn paint(rgb: u32, a: f32) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color(rgb, a));
    paint
}

fn rounded(r: Rect, radius: f32) -> Option<tiny_skia::Path> {
    // The usual circle from cubic curves.
    const K: f32 = 0.5523;
    let c = radius.min(r.w / 2.).min(r.h / 2.);
    let (x0, y0, x1, y1, k) = (r.x, r.y, r.x + r.w, r.y + r.h, c * (1. - K));
    let mut p = PathBuilder::new();
    p.move_to(x0 + c, y0);
    p.line_to(x1 - c, y0);
    p.cubic_to(x1 - k, y0, x1, y0 + k, x1, y0 + c);
    p.line_to(x1, y1 - c);
    p.cubic_to(x1, y1 - k, x1 - k, y1, x1 - c, y1);
    p.line_to(x0 + c, y1);
    p.cubic_to(x0 + k, y1, x0, y1 - k, x0, y1 - c);
    p.line_to(x0, y0 + c);
    p.cubic_to(x0, y0 + k, x0 + k, y0, x0 + c, y0);
    p.close();
    p.finish()
}

/// Draws the cards, in points.
struct Artist {
    fonts: FontSystem,
    glyphs: SwashCache,
    canvas: Pixmap,
    scale: f32,
    /// The parts of what was drawn last that take a click.
    areas: Vec<(Rect, Does)>,
}

impl Artist {
    fn new() -> Self {
        let mut db = cosmic_text::fontdb::Database::new();
        db.load_font_data(include_bytes!("../../assets/fonts/SpaceGrotesk-Regular.ttf").to_vec());
        db.load_font_data(include_bytes!("../../assets/fonts/SpaceGrotesk-Medium.ttf").to_vec());
        // For the letters Space Grotesk doesn't have.
        db.load_system_fonts();
        let fonts = FontSystem::new_with_locale_and_db("en".into(), db);
        Self { fonts, glyphs: SwashCache::new(), canvas: Pixmap::new(1, 1).unwrap(), scale: 1., areas: Vec::new() }
    }

    fn cards(&mut self, cards: &Cards, (x, y): (f32, f32), scale: f32) -> Pixmap {
        self.scale = scale;
        self.canvas = Pixmap::new((WIDTH * scale) as u32, (HEIGHT * scale) as u32).unwrap();
        self.areas.clear();
        // Above the orb, or below it when it's at the top.
        let lift = |above: f32| if cards.top { -above } else { above };
        if cards.buttons {
            for (side, does) in [(-1., Does::Discard), (1., Does::Finish)] {
                self.button(x + 33. * side, y - lift(33.), does, cards.over == Some(does));
            }
        }
        if !cards.words.is_empty() {
            // The words sit on a line of their own and grow up from it.
            let base = y - lift(if cards.top { 78. } else { 140. }) + 60.;
            self.words(&cards.words, x, base, cards.over == Some(Does::HideWords));
        }
        if let Some((lead, text)) = &cards.toast {
            self.toast(lead, text, None, x, y - lift(if cards.toast_high { 74. } else { 28. }));
        } else if cards.tip {
            self.toast("Dictate", "", Some(crate::hotkey::KEY), x, y - lift(34.));
        }
        std::mem::replace(&mut self.canvas, Pixmap::new(1, 1).unwrap())
    }

    fn fill(&mut self, r: Rect, radius: f32, paint: &Paint) {
        if let Some(path) = rounded(r, radius) {
            self.canvas.fill_path(&path, paint, FillRule::Winding, Transform::from_scale(self.scale, self.scale), None);
        }
    }

    fn line(&mut self, r: Rect, radius: f32, paint: &Paint) {
        let inside = Rect { x: r.x + 0.5, y: r.y + 0.5, w: r.w - 1., h: r.h - 1. };
        if let Some(path) = rounded(inside, radius) {
            self.canvas.stroke_path(&path, paint, &Stroke::default(), Transform::from_scale(self.scale, self.scale), None);
        }
    }

    /// A card: its shadow, a top-lit ground and a fine edge.
    fn card(&mut self, r: Rect, radius: f32, edge: (u32, f32)) {
        const BLUR: i32 = 12;
        for i in (0..BLUR).rev() {
            let i = i as f32;
            let grown = Rect { x: r.x - i, y: r.y - i + 3., w: r.w + i * 2., h: r.h + i * 2. };
            self.fill(grown, radius + i, &paint(0x000000, 0.03));
        }
        let ground = LinearGradient::new(
            Point::from_xy(0., r.y),
            Point::from_xy(0., r.y + r.h),
            vec![GradientStop::new(0., color(0x30323c, 0.97)), GradientStop::new(1., color(GROUND, 0.97))],
            SpreadMode::Pad,
            Transform::identity(),
        );
        if let Some(shader) = ground {
            self.fill(r, radius, &Paint { shader, anti_alias: true, ..Default::default() });
        }
        self.line(r, radius, &paint(edge.0, edge.1));
    }

    fn lay_out(&mut self, text: &str, size: f32, line: f32, weight: u16, width: Option<f32>) -> Buffer {
        let s = self.scale;
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(size * s, line * s));
        buffer.set_size(&mut self.fonts, width.map(|w| w * s), None);
        buffer.set_text(&mut self.fonts, text, &Attrs::new().family(Family::Name(SANS)).weight(Weight(weight)), Shaping::Advanced);
        buffer.shape_until_scroll(&mut self.fonts, false);
        buffer
    }

    /// How wide it came out, in points.
    fn width(&self, text: &Buffer) -> f32 {
        text.layout_runs().map(|r| r.line_w).fold(0., f32::max) / self.scale
    }

    fn write(&mut self, text: &Buffer, x: f32, y: f32, rgb: u32) {
        let (left, top) = ((x * self.scale).round() as i32, (y * self.scale).round() as i32);
        let (w, h) = (self.canvas.width() as i32, self.canvas.height() as i32);
        let pixels = self.canvas.pixels_mut();
        text.draw(&mut self.fonts, &mut self.glyphs, Ink::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8), |gx, gy, _, _, ink| {
            let (px, py) = (left + gx, top + gy);
            if px < 0 || py < 0 || px >= w || py >= h || ink.a() == 0 {
                return;
            }
            let under = &mut pixels[(py * w + px) as usize];
            let a = ink.a() as u32;
            let mix = |over: u8, under: u8| ((over as u32 * a + under as u32 * (255 - a)) / 255) as u8;
            let alpha = mix(255, under.alpha());
            let of = |over: u8, under: u8| mix(over, under).min(alpha);
            *under = PremultipliedColorU8::from_rgba(of(ink.r(), under.red()), of(ink.g(), under.green()), of(ink.b(), under.blue()), alpha).unwrap();
        });
    }

    /// A × or a ✓, centred.
    fn mark(&mut self, tick: bool, x: f32, y: f32, size: f32, paint: &Paint) {
        let mut p = PathBuilder::new();
        if tick {
            p.move_to(x - size, y + size * 0.1);
            p.line_to(x - size * 0.3, y + size * 0.8);
            p.line_to(x + size, y - size * 0.8);
        } else {
            p.move_to(x - size, y - size);
            p.line_to(x + size, y + size);
            p.move_to(x + size, y - size);
            p.line_to(x - size, y + size);
        }
        if let Some(path) = p.finish() {
            let stroke = Stroke { width: 1.2, line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
            self.canvas.stroke_path(&path, paint, &stroke, Transform::from_scale(self.scale, self.scale), None);
        }
    }

    fn button(&mut self, x: f32, y: f32, does: Does, over: bool) {
        let r = Rect::around(x, y, 22., 22.);
        self.fill(r, 11., &paint(GROUND, 0.92));
        self.line(r, 11., &paint(HAIR, 1.));
        self.mark(does == Does::Finish, x, y, 3.5, &paint(if over { GOLD } else { CREAM }, 1.));
        self.areas.push((r, does));
    }

    fn words(&mut self, text: &str, x: f32, base: f32, over: bool) {
        let tail = crate::ui::caption_tail(text);
        let width = crate::ui::caption_width(&tail);
        let laid = self.lay_out(&tail, 15., 24., 400, Some(width - 50.));
        let height = 28. + 24. * laid.layout_runs().count() as f32;
        let r = Rect { x: x - width / 2., y: base - height, w: width, h: height };
        self.card(r, 16., (CREAM, 0.07));
        self.write(&laid, r.x + 20., r.y + 14., CREAM);
        let close = Rect { x: r.x + r.w - 26., y: r.y + 8., w: 18., h: 18. };
        self.fill(close, 9., &paint(CREAM, if over { 0.16 } else { 0.08 }));
        self.mark(false, close.x + 9., close.y + 9., 2.8, &paint(CREAM, if over { 1. } else { 0.55 }));
        self.areas.push((close, Does::HideWords));
    }

    fn toast(&mut self, lead: &str, text: &str, key: Option<&str>, x: f32, y: f32) {
        let lead = self.lay_out(lead, 12.5, 18., 400, None);
        let text = (!text.is_empty()).then(|| self.lay_out(text, 12.5, 18., 500, None));
        let key = key.map(|k| self.lay_out(k, 11., 14., 500, None));
        let mut width = 9. + 12. + 8. + self.width(&lead) + 14.;
        width += text.as_ref().map_or(0., |t| 8. + self.width(t)) + key.as_ref().map_or(0., |k| 8. + self.width(k) + 12.);
        let r = Rect::around(x, y, width.min(WIDTH - 40.), 30.);
        self.card(r, 15., (CREAM, 0.07));
        // The resting dot in miniature: black, with its gold point.
        let dot = Rect::around(r.x + 15., y, 12., 12.);
        self.fill(dot, 6., &paint(0x0c0c0f, 1.));
        self.fill(Rect::around(r.x + 15., y, 3., 3.), 1.5, &paint(GOLD, 1.));
        let mut at = r.x + 29.;
        self.write(&lead, at, y - 9., SLATE);
        at += self.width(&lead) + 8.;
        if let Some(text) = &text {
            self.write(text, at, y - 9., CREAM);
        }
        if let Some(key) = &key {
            let cap = Rect { x: at, y: y - 9., w: self.width(key) + 12., h: 18. };
            self.fill(cap, 4., &paint(CREAM, 0.06));
            self.line(cap, 4., &paint(CREAM, 0.25));
            self.write(key, at + 6., y - 7., CREAM);
        }
    }
}

// What the compositor says.

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for Wayland {
    fn event(wl: &mut Self, layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, event: zwlr_layer_surface_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, .. } => {
                layer.ack_configure(serial);
                wl.configured = true;
            }
            zwlr_layer_surface_v1::Event::Closed => wl.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for Wayland {
    fn event(wl: &mut Self, _: &wl_surface::WlSurface, event: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_surface::Event::PreferredBufferScale { factor } = event {
            wl.scale = factor.clamp(1, 4) as u32;
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for Wayland {
    fn event(wl: &mut Self, _: &wl_output::WlOutput, event: wl_output::Event, id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let Some(screen) = wl.screens.get_mut(id) else { return };
        match event {
            wl_output::Event::Geometry { model, .. } => screen.model = model,
            wl_output::Event::Name { name } => screen.connector = name,
            wl_output::Event::Scale { factor } => screen.scale = factor.clamp(1, 4) as u32,
            wl_output::Event::Done => wl.publish(),
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, std::sync::Arc<AtomicBool>> for Wayland {
    fn event(_: &mut Self, _: &wl_buffer::WlBuffer, event: wl_buffer::Event, busy: &std::sync::Arc<AtomicBool>, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_buffer::Event::Release = event {
            busy.store(false, Ordering::Relaxed);
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Wayland {
    fn event(wl: &mut Self, seat: &wl_seat::WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = event {
            let mouse = has.contains(wl_seat::Capability::Pointer);
            if mouse && wl.pointer.is_none() {
                wl.pointer = Some(seat.get_pointer(qh, ()));
            } else if !mouse {
                wl.pointer = None;
                wl.at = None;
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Wayland {
    fn event(wl: &mut Self, pointer: &wl_pointer::WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match event {
            wl_pointer::Event::Enter { serial, surface_x, surface_y, .. } => {
                wl.at = Some((surface_x, surface_y));
                // Everything here that has the pointer takes a click: show the hand.
                if let Some(shapes) = &wl.shapes {
                    let device = shapes.get_pointer(pointer, qh, ());
                    device.set_shape(serial, wp_cursor_shape_device_v1::Shape::Pointer);
                    device.destroy();
                }
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => wl.at = Some((surface_x, surface_y)),
            wl_pointer::Event::Leave { .. } => wl.at = None,
            // The left button.
            wl_pointer::Event::Button { button: 0x110, state: WEnum::Value(wl_pointer::ButtonState::Pressed), .. } => wl.clicked = wl.at,
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Wayland {
    fn event(wl: &mut Self, registry: &wl_registry::WlRegistry, event: wl_registry::Event, _: &GlobalListContents, _: &Connection, qh: &QueueHandle<Self>) {
        match event {
            wl_registry::Event::Global { name, interface, version } => wl.add_screen(registry, &Global { name, interface, version }, qh),
            wl_registry::Event::GlobalRemove { name } => {
                wl.screens.remove(&name);
                wl.publish();
            }
            _ => {}
        }
    }
}

delegate_noop!(Wayland: ignore wl_compositor::WlCompositor);
delegate_noop!(Wayland: ignore wl_region::WlRegion);
delegate_noop!(Wayland: ignore wl_shm::WlShm);
delegate_noop!(Wayland: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Wayland: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(Wayland: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(Wayland: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
