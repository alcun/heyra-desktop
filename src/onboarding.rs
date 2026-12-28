//! The first run: a quiet window with the orb in it, one thing at a time.
//! Each step asks for one permission with a line on why, and steps that are
//! already done are skipped. Closing it at any point is fine; Home's setup
//! list covers whatever is left.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnimationExt, App, Bounds, Context, FontWeight, ImageSource, IntoElement, ParentElement, Render, RenderImage,
    Stateful, Styled, Window, WindowBounds, WindowOptions, div, img, point, px, rgb, size,
};
use gpui::prelude::*;

use crate::gpu_orb::{Gpu, Motion};
use crate::setup::{self, Mic};
use crate::ui::{CREAM, GOLD, GROUND, MONO, SANS, SLATE, alpha};
use crate::model::Choice;
use crate::worker::{Cmd, Phase, Shared};
use std::sync::mpsc::Sender;

/// The orb's size in the window, in points.
const ORB: f32 = 200.;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Welcome,
    Model,
    Microphone,
    Access,
    FnKey,
    Try,
    Ready,
    Keep,
}

pub struct Onboarding {
    state: Shared,
    cmds: Sender<Cmd>,
    step: Step,
    gpu: Option<Gpu>,
    motion: Motion,
    last: Instant,
    frame: Option<Arc<RenderImage>>,
    /// Takes in History when "Try it" began; one more means it worked.
    takes_before: usize,
    /// Only the model step, for installs from before there was a choice.
    models_only: bool,
    /// macOS's Accessibility prompt has been shown; after that the button opens the pane.
    asked_access: bool,
}

pub fn open(cx: &mut App, state: Shared, cmds: Sender<Cmd>) {
    open_at(cx, state, cmds, false);
}

/// The model step on its own, once, for someone updating from before model choice.
pub fn open_models(cx: &mut App, state: Shared, cmds: Sender<Cmd>) {
    open_at(cx, state, cmds, true);
}

fn open_at(cx: &mut App, state: Shared, cmds: Sender<Cmd>, models_only: bool) {
    cx.activate(true); // before the window: see ui::open_main
    let bounds = Bounds::centered(None, size(px(560.), px(520.)), cx);
    cx.open_window(
        WindowOptions {
            app_id: Some("heyra".into()), // Linux: matches heyra.desktop, for the name and icon
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(if models_only { "Heyra" } else { "Welcome to Heyra" }.into()),
                appears_transparent: cfg!(target_os = "macos"), // Windows keeps its own title bar: minimise, drag, close
                traffic_light_position: Some(point(px(14.), px(14.))),
            }),
            is_resizable: false,
            ..Default::default()
        },
        |_, cx| {
            cx.new(|_| Onboarding {
                state,
                cmds,
                step: if models_only { Step::Model } else { Step::Welcome },
                gpu: Gpu::new().ok(),
                // It begins as the resting dot and grows into the orb.
                motion: Motion::new(0.12),
                last: Instant::now(),
                frame: None,
                takes_before: 0,
                models_only,
                asked_access: false,
            })
        },
    )
    .ok();
}

impl Onboarding {
    /// Is this step already done, so there's nothing to ask?
    fn done(&self, step: Step) -> bool {
        let checks = self.state.lock().unwrap().checks;
        match step {
            Step::Microphone => checks.mic == Mic::Allowed,
            Step::Access => checks.accessibility,
            Step::FnKey => checks.fn_free,
            Step::Welcome | Step::Model | Step::Try | Step::Ready | Step::Keep => false,
        }
    }

    fn advance(&mut self) {
        const ORDER: [Step; 8] = [Step::Welcome, Step::Model, Step::Microphone, Step::Access, Step::FnKey, Step::Try, Step::Ready, Step::Keep];
        let at = ORDER.iter().position(|&s| s == self.step).unwrap_or(0);
        self.step = ORDER[at + 1..].iter().copied().find(|&s| !self.done(s)).unwrap_or(Step::Keep);
        if self.step == Step::Try {
            self.takes_before = self.state.lock().unwrap().history.len();
        }
    }

    /// The orb, drawn by the same shader as the overlay, one frame per render.
    fn orb(&mut self, window: &mut Window, listening: bool, writing: bool, level: f32) -> Option<Arc<RenderImage>> {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.1);
        self.last = now;
        self.motion.step(dt, listening, writing, false, level, 1.0);
        let gpu = self.gpu.as_ref()?;
        let pixels = (ORB * window.scale_factor()) as u64;
        let mut uniforms = self.motion.uniforms();
        uniforms.res = [pixels as f32, pixels as f32];
        let bgra = gpu.snapshot(pixels, &uniforms);
        let buffer = image::RgbaImage::from_raw(pixels as u32, pixels as u32, bgra)?;
        let frame = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
        if let Some(old) = self.frame.replace(frame.clone()) {
            let _ = window.drop_image(old);
        }
        Some(frame)
    }
}

/// The globe printed on the fn key, in thin lines: an outline, a meridian, the equator.
fn globe() -> gpui::Div {
    let line = alpha(CREAM, 0.75);
    div()
        .relative()
        .flex_none()
        .size(px(10.))
        .rounded_full()
        .border_1()
        .border_color(line)
        .child(div().absolute().top(px(-1.)).left(px(2.5)).w(px(3.)).h(px(10.)).rounded_full().border_1().border_color(line))
        .child(div().absolute().top(px(3.5)).left(px(0.)).w(px(8.)).h(px(1.)).bg(line))
}

/// The fn key, drawn as a key: 🌐 fn.
fn keycap() -> gpui::Div {
    div()
        .flex_none()
        .px(px(6.))
        .h(px(20.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(5.))
        .border_1()
        .border_b_2()
        .border_color(alpha(CREAM, 0.22))
        .bg(alpha(CREAM, 0.06))
        .font_family(MONO)
        .text_size(px(11.5))
        .text_color(rgb(CREAM))
        // The Mac's key has the globe on it; Windows' is plain.
        .children(cfg!(target_os = "macos").then(globe))
        .child(if cfg!(target_os = "macos") { "fn" } else { "Right Ctrl" })
}

/// One line of text, with "fn" shown as the key.
fn line(text: &str) -> gpui::Div {
    let mut row = div().flex().flex_wrap().justify_center().items_center().gap(px(5.));
    let mut run = String::new();
    for word in text.split(' ') {
        let rest = word.strip_prefix("fn").filter(|r| r.chars().all(|c| !c.is_alphanumeric()));
        let Some(rest) = rest else {
            if !run.is_empty() {
                run.push(' ');
            }
            run.push_str(word);
            continue;
        };
        if !run.is_empty() {
            row = row.child(div().child(std::mem::take(&mut run)));
        }
        // Punctuation stays against the key: "fn,".
        row = row.child(div().flex().items_center().child(keycap()).children((!rest.is_empty()).then(|| rest.to_string())));
    }
    if !run.is_empty() {
        row = row.child(div().child(run));
    }
    row
}

impl Onboarding {
    /// The listed models as three tiles, one picked already. Picking another starts its download now.
    fn models(&self, cx: &mut Context<Self>) -> gpui::Div {
        // The pick shows at once; the model behind it loads in its own time.
        let chosen = {
            let s = self.state.lock().unwrap();
            s.switching.clone().unwrap_or_else(|| s.model.clone())
        };
        let tiles = crate::model::WELCOME.iter().enumerate().map(|(i, m)| {
            let selected = chosen == Choice::Listed(m.id);
            let picked_for_you = m.id == crate::model::default().id;
            let cmds = self.cmds.clone();
            let tone = if selected { GOLD } else { CREAM };
            div()
                .id(("model", i))
                .relative()
                .w(px(156.))
                .h(px(124.))
                .p(px(14.))
                .flex()
                .flex_col()
                .rounded(px(14.))
                .border_1()
                .border_color(alpha(tone, if selected { 0.6 } else { 0.10 }))
                .bg(alpha(tone, if selected { 0.09 } else { 0.025 }))
                .cursor_pointer()
                .hover(move |d| d.bg(alpha(tone, if selected { 0.12 } else { 0.05 })).border_color(alpha(tone, if selected { 0.7 } else { 0.2 })))
                .on_click(cx.listener(move |_, _, _, cx| {
                    let _ = cmds.send(Cmd::UseModel(Choice::Listed(m.id)));
                    cx.notify();
                }))
                // Top row: the pick on the left, the recommendation on the right.
                .child(
                    div()
                        .h(px(14.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .size(px(12.))
                                .rounded_full()
                                .border_1()
                                .border_color(alpha(if selected { GOLD } else { SLATE }, if selected { 0.9 } else { 0.45 }))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(selected, |d| {
                                    d.child(div().size(px(6.)).rounded_full().bg(rgb(GOLD)).with_animation(
                                        gpui::ElementId::Name(format!("pick-{}", m.id).into()),
                                        gpui::Animation::new(Duration::from_millis(380)).with_easing(gpui::ease_out_quint()),
                                        |d, t| d.opacity(t).size(px(1. + 5. * t)),
                                    ))
                                }),
                        )
                        .when(picked_for_you, |d| {
                            d.child(div().font_family(MONO).text_size(px(9.5)).text_color(alpha(GOLD, 0.9)).child("For you"))
                        }),
                )
                // Names and notes sit on the bottom, so a name that wraps doesn't push the rest out of line.
                .child(div().flex_1())
                .child(
                    div()
                        .text_size(px(14.5))
                        .line_height(px(19.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if selected { CREAM } else { SLATE }))
                        .child(m.name),
                )
                .child(div().pt(px(3.)).text_size(px(12.)).text_color(alpha(SLATE, 0.85)).child(m.note))
                .child(div().pt(px(10.)).font_family(MONO).text_size(px(10.5)).text_color(alpha(SLATE, 0.7)).child(format!("{} MB", m.mb)))
                // In one after another.
                .with_animation(
                    ("model-in", i),
                    gpui::Animation::new(Duration::from_millis(560 + 90 * i as u64)).with_easing(gpui::ease_out_quint()),
                    move |d, t| {
                        let lead = 90. * i as f32 / (560. + 90. * i as f32);
                        let t = ((t - lead) / (1. - lead)).clamp(0., 1.);
                        d.opacity(t).mt(px(12. * (1. - t)))
                    },
                )
        });
        div().pt(px(8.)).flex().gap(px(10.)).children(tiles)
    }
}

/// A soft rounded button; the main one is lit.
fn pill(id: &'static str, text: impl Into<gpui::SharedString>, main: bool) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(22.))
        .h(px(36.))
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(alpha(if main { GOLD } else { CREAM }, if main { 0.55 } else { 0.12 }))
        .bg(alpha(if main { GOLD } else { CREAM }, if main { 0.10 } else { 0.0 }))
        .text_size(px(13.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if main { CREAM } else { SLATE }))
        .cursor_pointer()
        .hover(move |d| d.bg(alpha(if main { GOLD } else { CREAM }, if main { 0.18 } else { 0.05 })).text_color(rgb(CREAM)))
        .child(text.into())
}

impl Render for Onboarding {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (phase, level, progress, history_len, last_text, retry, failure) = {
            let s = self.state.lock().unwrap();
            (s.phase, s.level, s.progress, s.history.len(), s.history.last().map(|e| e.text.clone()), s.retry.clone(),
             s.model_error.as_ref().map(|(_, e)| e.clone()))
        };
        let retry_in = retry.as_ref().map(|(_, at)| at.saturating_duration_since(Instant::now()).as_secs() + 1);
        let failed = phase == Phase::Error && failure.is_some();
        // Steps that finish outside this window (System Settings) move on by themselves.
        if matches!(self.step, Step::Access | Step::FnKey) && self.done(self.step) {
            self.advance();
        }
        let mic = self.state.lock().unwrap().checks.mic;
        let listening = mic == Mic::Allowed && self.step != Step::Welcome && phase != Phase::Transcribing;
        let frame = self.orb(window, listening, phase == Phase::Transcribing, level);
        let tried = self.step == Step::Try && history_len > self.takes_before;
        let loading = phase == Phase::Loading;

        // (title, words, main button, other button)
        let (title, words, main, other): (String, String, Option<&'static str>, Option<&'static str>) = match self.step {
            Step::Welcome => (
                "Heyra".into(),
                format!("Push-to-talk dictation. Runs on this {}, offline.", crate::ui::MACHINE),
                Some("Set up"),
                None,
            ),
            Step::Model if self.models_only => (
                "New voice models".into(),
                "Pick one or keep yours.".into(),
                Some("Done"),
                None,
            ),
            Step::Model => (
                "Voice model".into(),
                "Runs locally. Change it in Settings.".into(),
                Some("Continue"),
                None,
            ),
            Step::Microphone => match mic {
                Mic::Allowed => ("Microphone".into(), "Say something. The orb follows your level.".into(), Some("Continue"), None),
                Mic::Denied => (
                    "Microphone blocked".into(),
                    "System Settings → Privacy & Security → Microphone → Heyra.".into(),
                    Some("Open Settings"),
                    Some("Skip"),
                ),
                Mic::Unknown => (
                    "Microphone".into(),
                    "Records only while fn is held.".into(),
                    Some("Allow"),
                    None,
                ),
            },
            Step::Access if cfg!(target_os = "linux") => (
                "Keyboard access".into(),
                "Lets Heyra hear fn and paste text.\nAsks for your password once. Any app you run can then read the keyboard too.".into(),
                Some("Allow"),
                Some("Skip"),
            ),
            Step::Access => (
                "Accessibility".into(),
                "Needed to read fn and paste text.\nPrivacy & Security → Accessibility → Heyra.".into(),
                Some("Open Settings"),
                Some("Skip"),
            ),
            Step::FnKey => (
                "fn key".into(),
                "Keyboard → Press 🌐 key to → Do Nothing.\nOtherwise fn also opens the emoji picker.".into(),
                Some("Open Keyboard Settings"),
                Some("Skip"),
            ),
            Step::Try if tried => (String::new(), "Working.".into(), Some("Continue"), None),
            Step::Try if failed => (
                "Download failed".into(),
                failure.clone().unwrap_or_default(),
                Some("Retry"),
                Some("Choose another"),
            ),
            Step::Try if loading && retry.is_some() => (
                "Downloading".into(),
                format!("{}\nRetrying in {} s.", retry.as_ref().map(|(w, _)| w.as_str()).unwrap_or(""), retry_in.unwrap_or(1)),
                None,
                Some("Done"),
            ),
            Step::Try if loading => (
                "Downloading".into(),
                match progress {
                    Some(p) if p >= 0.999 => "Loading the voice model…".into(),
                    Some(p) => format!("Voice model · {}%", (p * 100.) as u32),
                    None => "Voice model".into(),
                },
                None,
                Some("Done"),
            ),
            Step::Try => ("Test".into(), "Hold fn, speak, release.".into(), None, Some("Skip")),
            Step::Ready => (
                "Ready".into(),
                "Hold fn in any text field.\nDouble-tap fn: hands-free. Esc: cancel.".into(),
                Some("Continue"),
                None,
            ),
            Step::Keep => (
                "Done".into(),
                format!("Takes are saved in History, on this {}.\nKey, model, mic: Settings.\nHeyra runs from the {}.", crate::ui::MACHINE, if cfg!(target_os = "macos") { "menu bar" } else if cfg!(windows) { "notification area" } else { "system tray" }),
                Some("Done"),
                None,
            ),
        };

        let step = self.step;
        let mic_now = mic;
        let failed_now = failed;
        let act = cx.listener(move |this, _, window, cx| {
            match step {
                // Done: if a model is still coming down, show where it's going.
                Step::Model if this.models_only => {
                    let downloading = this.state.lock().unwrap().switching.is_some();
                    window.remove_window();
                    if downloading {
                        crate::ui::open_settings(cx, this.state.clone(), this.cmds.clone());
                    }
                }
                Step::Welcome | Step::Model => this.advance(),
                Step::Microphone => match mic_now {
                    Mic::Allowed => this.advance(),
                    Mic::Denied => setup::open_settings(setup::PANE_MICROPHONE),
                    // macOS asks now; the answer moves this step on.
                    Mic::Unknown => {
                        let state = this.state.clone();
                        setup::request_mic(move |granted| {
                            let mut s = state.lock().unwrap();
                            s.checks.mic = if granted { Mic::Allowed } else { Mic::Denied };
                            s.mic_go = true;
                        });
                    }
                },
                // macOS's own prompt once (it adds Heyra to the list); then the pane.
                Step::Access if cfg!(target_os = "macos") && !this.asked_access => {
                    this.asked_access = true;
                    crate::hotkey::trusted(true);
                }
                Step::Access => setup::open_settings(setup::PANE_ACCESSIBILITY),
                Step::FnKey => setup::open_settings(setup::PANE_KEYBOARD),
                // Resume the download that failed.
                Step::Try if failed_now => {
                    let model = this.state.lock().unwrap().model.clone();
                    let _ = this.cmds.send(Cmd::UseModel(model));
                }
                Step::Try => this.advance(),
                Step::Ready => this.advance(),
                // Off it goes, to the dot it lives in.
                Step::Keep => {
                    this.state.lock().unwrap().toast =
                        Some(("Ready".into(), format!("Hold {} anywhere", crate::hotkey::KEY), Instant::now()));
                    window.remove_window();
                    // Bring Home forward, opening it only if it isn't already.
                    match cx.windows().into_iter().find_map(|w| w.downcast::<crate::ui::Main>()) {
                        Some(w) => {
                            let _ = w.update(cx, |_, window, _| window.activate_window());
                        }
                        None => crate::ui::open_main(cx, this.state.clone(), this.cmds.clone()),
                    }
                    cx.activate(true);
                }
            }
            cx.notify();
        });
        let skip = cx.listener(move |this, _, window, cx| {
            if step == Step::Keep {
                window.remove_window();
                crate::ui::open_main(cx, this.state.clone(), this.cmds.clone());
            } else if step == Step::Try && failed_now {
                this.step = Step::Model;
            } else {
                this.advance();
            }
            cx.notify();
        });

        // The model list needs the room: the orb steps back for it.
        let orb = if step == Step::Model { ORB * 0.55 } else { ORB };
        let content = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .when(tried, |d| {
                d.child(
                    div()
                        .max_w(px(360.))
                        .text_center()
                        .text_size(px(19.))
                        .line_height(px(27.))
                        .text_color(rgb(CREAM))
                        .child(format!("“{}”", last_text.clone().unwrap_or_default())),
                )
            })
            .when(!title.is_empty(), |d| {
                d.child(div().text_size(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(CREAM)).child(title))
            })
            .child(
                div()
                    .max_w(px(400.))
                    .text_center()
                    .text_size(px(14.))
                    .line_height(px(22.))
                    .text_color(rgb(SLATE))
                    .children(words.lines().map(line).collect::<Vec<_>>()),
            )
            .when(step == Step::Model, |d| d.child(self.models(cx)))
            .child(
                div()
                    .pt(px(16.))
                    .flex()
                    .gap(px(10.))
                    .children(main.map(|t| pill("main", t, true).on_click(act)))
                    .children(other.map(|t| pill("other", t, false).on_click(skip))),
            )
            .with_animation(
                gpui::ElementId::Name(format!("{step:?}{tried}").into()),
                gpui::Animation::new(Duration::from_millis(520)).with_easing(gpui::ease_out_quint()),
                |d, t| d.opacity(t).mt(px(10. * (1. - t))),
            );

        div()
            .size_full()
            .font_family(SANS)
            .bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(rgb(0x23252c), 0.),
                gpui::linear_color_stop(rgb(GROUND), 1.),
            ))
            .flex()
            .flex_col()
            .items_center()
            .pt(px(56.))
            .child(div().size(px(orb)).children(frame.map(|f| img(ImageSource::Render(f)).size(px(orb)))))
            .child(div().pt(px(20.)).child(content))
            // The model downloads behind every step; a hairline shows how far.
            .when_some(progress.filter(|_| loading && step != Step::Try), |d, p| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(26.))
                        .left_0()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_family(MONO)
                                .text_size(px(10.5))
                                .text_color(alpha(SLATE, 0.8))
                                .child(match retry_in {
                                    Some(secs) => format!("Voice model · retrying in {secs} s"),
                                    None if p >= 0.999 => "Voice model · setting up".into(),
                                    None => format!("Voice model · {}%", (p * 100.) as u32),
                                }),
                        )
                        .child(
                            div()
                                .w(px(160.))
                                .h(px(2.))
                                .rounded_full()
                                .bg(alpha(CREAM, 0.08))
                                .child(div().h_full().w(px(160. * p)).rounded_full().bg(alpha(GOLD, 0.7))),
                        ),
                )
            })
    }
}
