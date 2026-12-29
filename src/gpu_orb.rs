//! The orb on the GPU: our own Metal shader in a small native overlay window. Windows and
//! Linux have the same shader in orb.hlsl and orb.wgsl, each with its own way of drawing it:
//! change all three.
//!
//! Light woven through a sphere as thin glowing sheets (a warped gyroid field),
//! wound in shells around a leaning axis with a soft spine of light through it.
//! Talking winds it tighter and brighter; when you let go it releases, the
//! winding loosening and racing outward while Heyra writes.
//!
//! Original shader. It shares only the general technique (ray marching through
//! emissive fog) with Orbkit's examples, none of their code.

#![allow(unexpected_cfgs)] // objc 0.2's macros check a cfg this crate doesn't declare

#[cfg(target_os = "macos")]
use cocoa::appkit::{NSBackingStoreType, NSScreen, NSView, NSWindowStyleMask};
#[cfg(target_os = "macos")]
use cocoa::base::{NO, YES, id, nil};
#[cfg(target_os = "macos")]
use cocoa::foundation::{NSPoint, NSRect, NSSize};
#[cfg(target_os = "macos")]
use metal::{
    CommandQueue, CompileOptions, Device, MTLClearColor, MTLLoadAction, MTLOrigin, MTLPixelFormat,
    MTLPrimitiveType, MTLRegion, MTLSize, MTLStorageMode, MTLStoreAction, MTLTextureUsage, MetalLayer,
    RenderPassDescriptor, RenderPipelineDescriptor, RenderPipelineState, TextureDescriptor, TextureRef,
};
#[cfg(target_os = "macos")]
use core_graphics_types::geometry::CGSize;
#[cfg(target_os = "macos")]
use objc::{class, msg_send, sel, sel_impl};

#[cfg(target_os = "macos")]
const SHADER: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct VOut { float4 pos [[position]]; };

vertex VOut vs(uint id [[vertex_id]]) {
    float2 p = float2((id << 1) & 2, id & 2);
    VOut o;
    o.pos = float4(p * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

struct U {
    float2 res;
    float time;
    float voice;
    float wave;
    float twist;
    float writing;
    float scale;
};

float3x3 rot_y(float a) {
    float c = cos(a), s = sin(a);
    return float3x3(float3(c, 0, -s), float3(0, 1, 0), float3(s, 0, c));
}

float3x3 rot_z(float a) {
    float c = cos(a), s = sin(a);
    return float3x3(float3(c, s, 0), float3(-s, c, 0), float3(0, 0, 1));
}

fragment float4 fs(VOut in [[stage_in]], constant U& u [[buffer(0)]]) {
    float2 frame_uv = (in.pos.xy * 2.0 - u.res) / min(u.res.x, u.res.y);
    frame_uv.y = -frame_uv.y;
    float2 uv = frame_uv / max(u.scale, 0.05);

    const float CAM = 2.6;
    const float FOCAL = 1.6;
    float3 ro = float3(0.0, 0.0, CAM);
    float3 rd = normalize(float3(uv, -FOCAL));

    float3 gold = float3(0.85, 0.64, 0.40);
    float3 cream = float3(0.96, 0.91, 0.80);
    float3 lavender = float3(0.62, 0.59, 0.76);

    float3 col = float3(0.0);
    // March only through the unit sphere.
    float b = dot(ro, rd);
    float h = b * b - (dot(ro, ro) - 1.0);
    if (h > 0.0) {
        float sh = sqrt(h);
        float t0 = -b - sh;
        float t1 = -b + sh;
        const int STEPS = 72;
        float dt = (t1 - t0) / float(STEPS);
        float t = t0 + dt * 0.5;
        float3x3 lean = rot_z(0.3);
        for (int i = 0; i < STEPS; i++) {
            float3 p = lean * (ro + rd * t);
            float r = length(p);
            // Shells wound around the axis by their radius; the winding travels outward.
            float3 q = rot_y(u.twist * r * 3.1 - u.wave) * p;
            // Turbulence: the field folds into itself at a few scales.
            float3 w = q * 2.4;
            for (int k = 1; k < 6; k++) {
                float fk = float(k);
                w += sin(w.zxy * fk * 1.1 + u.time * 0.35 * fk) * (0.45 / fk);
            }
            // Thin luminous sheets where a gyroid crosses zero.
            float g = sin(w.x) * cos(w.y) + sin(w.y) * cos(w.z) + sin(w.z) * cos(w.x);
            float sheet = 0.035 / (g * g + 0.035);
            // A soft spine of light along the axis.
            float axis = length(q.xz);
            float spine = exp(-axis * axis * 16.0) * (0.35 + 0.9 * u.voice + 0.6 * u.writing);
            // Dimmer toward the surface, so it reads as a volume and not a shell.
            float body = 1.0 - smoothstep(0.55, 1.0, r);
            float depth = float(i) / float(STEPS);
            float3 tint = mix(gold, cream, depth);
            tint = mix(tint, lavender, smoothstep(0.6, 1.0, r) * (1.0 - u.writing));
            tint = mix(tint, gold, u.writing * 0.5);
            col += tint * (sheet * 3.2 + spine * 1.2) * body * dt;
            t += dt;
        }
    }

    float exposure = 1.4 + 2.4 * u.voice + 1.2 * u.writing;
    float3 inner = 1.0 - exp(-col * exposure);
    // At rest the light goes out: the dot is just a small dark circle.
    float awake = smoothstep(0.14, 0.34, u.scale);
    inner *= awake;

    // A solid black body, like Siri's: the light reads on any background.
    float rs = FOCAL / sqrt(CAM * CAM - 1.0);
    float d = length(uv);
    float aa = 1.5 / (min(u.res.x, u.res.y) * 0.5 * max(u.scale, 0.05));
    float disc = 1.0 - smoothstep(rs - aa, rs + aa, d);
    // A faint cream rim so the edge is defined against dark backgrounds.
    inner += mix(gold, cream, 0.5) * smoothstep(rs * 0.8, rs, d) * disc * (0.12 + 0.2 * u.voice) * max(awake, 0.5);

    // A soft halo outside the body.
    float halo = exp(-max(d - rs, 0.0) * 7.0) * (1.0 - disc) * (0.22 + 0.45 * u.voice + 0.3 * u.writing) * awake;
    float3 halo_col = mix(gold, cream, 0.3) * halo;

    // At rest, a tiny gold point at the centre of the dark dot, and a fine gold ring
    // just inside its edge, so it reads as a thing and not a stuck pixel.
    float rest = 1.0 - awake;
    float pip = (1.0 - smoothstep(rs * 0.13, rs * 0.2, d)) * rest;
    inner += gold * pip;
    float ring = (1.0 - smoothstep(0.0, aa * 0.9, abs(d - (rs - aa * 1.1)))) * rest;
    inner += gold * ring * 0.6;
    halo_col += gold * exp(-max(d - rs, 0.0) / (aa * 3.0)) * (1.0 - disc) * rest * 0.16;

    float3 rgb = inner * disc + halo_col;
    float a = disc + (1.0 - disc) * clamp(max(halo_col.r, max(halo_col.g, halo_col.b)) * 1.2, 0.0, 1.0);

    // Never draw to the window edge.
    float fade = 1.0 - smoothstep(0.86, 1.0, length(frame_uv));
    return float4(rgb * fade, a * fade);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Uniforms {
    pub res: [f32; 2],
    pub time: f32,
    pub voice: f32,
    pub wave: f32,
    pub twist: f32,
    pub writing: f32,
    /// Size of the orb in its window: about 0.3 for the idle dot, 1.0 in full.
    pub scale: f32,
}

/// How the orb moves: eased toward the voice, gold while writing. Shared by the
/// overlay and the welcome window so they feel the same.
pub struct Motion {
    clock: f32,
    wave: f32,
    twist: f32,
    smooth: f32,
    writing: f32,
    pub scale: f32,
}

impl Motion {
    pub fn new(scale: f32) -> Self {
        Self { clock: 0.0, wave: 0.0, twist: 1.0, smooth: 0.0, writing: 0.0, scale }
    }

    /// One frame. `listening`: follow `level`; `writing`: spin gold; `hovering`: a
    /// little gold at rest. `size` is the scale to ease toward.
    pub fn step(&mut self, dt: f32, listening: bool, writing: bool, hovering: bool, level: f32, size: f32) {
        let active = listening || writing;
        let target = if listening { (level * 1.25).min(1.0) } else { 0.0 };
        let rate = if target > self.smooth { 0.35 } else { 0.07 };
        self.smooth += (target - self.smooth) * rate;
        let gold = writing || hovering;
        self.writing += ((if gold { 1.0 } else { 0.0 }) - self.writing) * 0.12;
        self.scale += (size - self.scale) * if active { 0.22 } else { 0.1 };
        let twist_target = if writing { 0.35 } else { 1.0 + 1.6 * self.smooth };
        self.twist += (twist_target - self.twist) * 0.08;
        self.wave += dt * (if gold { 3.2 } else if listening { 0.6 + 2.0 * self.smooth } else { 0.25 });
        self.clock += dt * (if active || hovering { 0.8 + 1.2 * self.smooth } else { 0.3 });
    }

    pub fn uniforms(&self) -> Uniforms {
        Uniforms {
            time: self.clock,
            voice: self.smooth,
            wave: self.wave,
            twist: self.twist,
            writing: self.writing,
            scale: self.scale,
            ..Default::default()
        }
    }
}

#[cfg(target_os = "macos")]
pub struct Gpu {
    device: Device,
    queue: CommandQueue,
    pipeline: RenderPipelineState,
}

#[cfg(target_os = "macos")]
impl Gpu {
    pub fn new() -> Result<Self, String> {
        let device = Device::system_default().ok_or("no Metal device")?;
        let library = device
            .new_library_with_source(SHADER, &CompileOptions::new())
            .map_err(|e| format!("orb shader: {e}"))?;
        let desc = RenderPipelineDescriptor::new();
        let vs = library.get_function("vs", None)?;
        let fs = library.get_function("fs", None)?;
        desc.set_vertex_function(Some(&vs));
        desc.set_fragment_function(Some(&fs));
        desc.color_attachments().object_at(0).ok_or("attachment")?.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
        let pipeline = device.new_render_pipeline_state(&desc)?;
        let queue = device.new_command_queue();
        Ok(Self { device, queue, pipeline })
    }

    fn encode(&self, target: &TextureRef, u: &Uniforms) -> &metal::CommandBufferRef {
        let pass = RenderPassDescriptor::new();
        let color = pass.color_attachments().object_at(0).unwrap();
        color.set_texture(Some(target));
        color.set_load_action(MTLLoadAction::Clear);
        color.set_clear_color(MTLClearColor::new(0.0, 0.0, 0.0, 0.0));
        color.set_store_action(MTLStoreAction::Store);
        let buffer = self.queue.new_command_buffer();
        let encoder = buffer.new_render_command_encoder(pass);
        encoder.set_render_pipeline_state(&self.pipeline);
        encoder.set_fragment_bytes(0, std::mem::size_of::<Uniforms>() as u64, u as *const _ as *const _);
        encoder.draw_primitives(MTLPrimitiveType::Triangle, 0, 3);
        encoder.end_encoding();
        buffer
    }

    /// Render one frame offscreen and return BGRA bytes, premultiplied.
    pub fn snapshot(&self, size: u64, u: &Uniforms) -> Vec<u8> {
        let desc = TextureDescriptor::new();
        desc.set_width(size);
        desc.set_height(size);
        desc.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
        desc.set_storage_mode(MTLStorageMode::Shared);
        desc.set_usage(MTLTextureUsage::RenderTarget);
        let texture = self.device.new_texture(&desc);
        let buffer = self.encode(&texture, u);
        buffer.commit();
        buffer.wait_until_completed();
        let mut out = vec![0u8; (size * size * 4) as usize];
        texture.get_bytes(
            out.as_mut_ptr() as *mut _,
            size * 4,
            MTLRegion {
                origin: MTLOrigin { x: 0, y: 0, z: 0 },
                size: MTLSize { width: size, height: size, depth: 1 },
            },
            0,
        );
        out
    }
}

/// A borderless, click-through panel at the bottom centre, above the Dock, holding a Metal layer.
#[cfg(target_os = "macos")]
pub struct Overlay {
    panel: id,
    /// Centre of the orb in top-left screen points (GPUI's coordinates).
    pub centre: (f64, f64),
    layer: MetalLayer,
    gpu: Gpu,
    /// The panel's frame and its screen's pixels to a point, as last placed.
    at: (NSRect, f64),
    visible: bool,
}

#[cfg(target_os = "macos")]
const SIZE: f64 = 120.0;

/// Where the orb sits: under the menu bar, or (the default) above the Dock.
pub static ORB_TOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The orb shows at all.
pub static ORB_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Every screen, the one with the menu bar first, and where each is: Cocoa counts up from
/// that one's bottom, these count down.
#[cfg(target_os = "macos")]
fn all_screens() -> Vec<(id, crate::screens::Area)> {
    unsafe {
        let screens: id = msg_send![class!(NSScreen), screens];
        let count: u64 = msg_send![screens, count];
        (0..count)
            .map(|i| {
                let screen: id = msg_send![screens, objectAtIndex: i];
                let f = NSScreen::frame(screen);
                (screen, (f.origin.x, -(f.origin.y + f.size.height), f.size.width, f.size.height))
            })
            .collect()
    }
}

/// The screens the orb can go on.
#[cfg(target_os = "macos")]
pub fn screens() -> Vec<String> {
    crate::screens::names(&all_screens().iter().map(|(_, area)| *area).collect::<Vec<_>>())
}

/// The panel's frame for the orb's spot on its screen, in Cocoa's bottom-left points, and the
/// screen's pixels to a point. None while there's no screen (the Mac's asleep).
#[cfg(target_os = "macos")]
fn spot(top: bool) -> Option<(NSRect, f64)> {
    let all = all_screens();
    let (screen, _) = *all.get(crate::screens::pick(&all.iter().map(|(_, area)| *area).collect::<Vec<_>>()))?;
    let frame = unsafe { NSScreen::visibleFrame(screen) }; // excludes the Dock and menu bar
    let scale: f64 = unsafe { msg_send![screen, backingScaleFactor] };
    let x = frame.origin.x + (frame.size.width - SIZE) / 2.0;
    let y = if top { frame.origin.y + frame.size.height - SIZE - 6.0 } else { frame.origin.y + 18.0 };
    Some((NSRect::new(NSPoint::new(x, y), NSSize::new(SIZE, SIZE)), scale))
}

/// The centre of a frame, in top-left screen points (GPUI's coordinates).
#[cfg(target_os = "macos")]
unsafe fn centre_of(rect: NSRect) -> (f64, f64) {
    let screens: id = unsafe { msg_send![class!(NSScreen), screens] };
    let primary: id = unsafe { msg_send![screens, objectAtIndex: 0u64] };
    let top = unsafe { NSScreen::frame(primary) }.size.height;
    (rect.origin.x + SIZE / 2.0, top - (rect.origin.y + SIZE / 2.0))
}

#[cfg(target_os = "macos")]
impl Overlay {
    /// Must be called on the main thread.
    pub fn new() -> Result<Self, String> {
        let gpu = Gpu::new()?;
        unsafe {
            let (rect, scale) = spot(ORB_TOP.load(std::sync::atomic::Ordering::Relaxed)).ok_or("no screen to show it on")?;
            let style = NSWindowStyleMask::NSBorderlessWindowMask.bits() | (1 << 7); // non-activating panel
            let panel: id = msg_send![class!(NSPanel), alloc];
            let panel: id = msg_send![panel,
                initWithContentRect: rect
                styleMask: style
                backing: NSBackingStoreType::NSBackingStoreBuffered
                defer: NO];
            let clear: id = msg_send![class!(NSColor), clearColor];
            let _: () = msg_send![panel, setOpaque: NO];
            let _: () = msg_send![panel, setBackgroundColor: clear];
            let _: () = msg_send![panel, setHasShadow: NO];
            let _: () = msg_send![panel, setIgnoresMouseEvents: YES];
            let _: () = msg_send![panel, setReleasedWhenClosed: NO];
            let _: () = msg_send![panel, setLevel: 101i64]; // pop-up level, above normal windows
            // all spaces | stationary | full-screen auxiliary
            let _: () = msg_send![panel, setCollectionBehavior: (1u64 << 0) | (1u64 << 4) | (1u64 << 8)];

            let layer = MetalLayer::new();
            layer.set_device(&gpu.device);
            layer.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
            layer.set_opaque(false);
            layer.set_framebuffer_only(true);
            layer.set_contents_scale(scale);
            layer.set_drawable_size(CGSize::new(SIZE * scale, SIZE * scale));
            let view: id = msg_send![panel, contentView];
            view.setWantsLayer(YES);
            let _: () = msg_send![view, setLayer: layer.as_ref() as *const _ as id];
            let centre = centre_of(rect);
            Ok(Self { panel, centre, layer, gpu, at: (rect, scale), visible: false })
        }
    }

    /// Go to the top or bottom spot, wherever that is now: the Dock, the screens or their
    /// scale may have changed. True if it moved, and needs drawing again.
    pub fn place(&mut self, top: bool) -> bool {
        let Some((rect, scale)) = spot(top) else { return false };
        let (was, was_scale) = self.at;
        if (rect.origin.x, rect.origin.y, scale) == (was.origin.x, was.origin.y, was_scale) {
            return false;
        }
        self.at = (rect, scale);
        self.layer.set_contents_scale(scale);
        self.layer.set_drawable_size(CGSize::new(SIZE * scale, SIZE * scale));
        unsafe {
            let _: () = msg_send![self.panel, setFrame: rect display: YES];
            self.centre = centre_of(rect);
        }
        true
    }

    pub fn show(&mut self) {
        if !self.visible {
            let _: () = unsafe { msg_send![self.panel, orderFrontRegardless] };
            self.visible = true;
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            let _: () = unsafe { msg_send![self.panel, orderOut: nil] };
            self.visible = false;
        }
    }

    pub fn draw(&self, mut u: Uniforms) {
        if !self.visible {
            return;
        }
        u.res = [(SIZE * self.at.1) as f32; 2];
        let Some(drawable) = self.layer.next_drawable() else { return };
        let buffer = self.gpu.encode(drawable.texture(), &u);
        buffer.present_drawable(drawable);
        buffer.commit();
    }
}

/// The pointer, in top-left screen points (GPUI's coordinates).
#[allow(unexpected_cfgs)]
#[cfg(target_os = "macos")]
pub fn pointer() -> (f64, f64) {
    unsafe {
        let at: NSPoint = msg_send![class!(NSEvent), mouseLocation];
        let screens: id = msg_send![class!(NSScreen), screens];
        let primary: id = msg_send![screens, objectAtIndex: 0u64];
        (at.x, NSScreen::frame(primary).size.height - at.y)
    }
}

#[cfg(windows)]
pub use crate::orb::{Gpu, Overlay, pointer, screens};

/// Linux draws its own overlay (linux/overlay.rs), so the one here never exists.
#[cfg(target_os = "linux")]
pub use crate::orb::Gpu;

#[cfg(target_os = "linux")]
pub struct Overlay {
    pub centre: (f64, f64),
}

#[cfg(target_os = "linux")]
impl Overlay {
    pub fn place(&mut self, _top: bool) -> bool {
        false
    }

    pub fn show(&mut self) {}

    pub fn hide(&mut self) {}

    pub fn draw(&self, _u: Uniforms) {}
}

#[cfg(target_os = "linux")]
pub use crate::overlay::screens;

#[cfg(target_os = "linux")]
pub fn pointer() -> (f64, f64) {
    (f64::MIN, f64::MIN)
}
