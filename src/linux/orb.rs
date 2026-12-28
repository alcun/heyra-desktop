//! The orb on Linux: the same shader in WGSL, drawn off screen through Vulkan. The window
//! it's shown in is in overlay.rs.

use std::sync::{Mutex, OnceLock};

use blade_graphics as gpu;

use crate::gpu_orb::Uniforms;

// Eight floats, no padding.
unsafe impl bytemuck::Zeroable for Uniforms {}
unsafe impl bytemuck::Pod for Uniforms {}

#[derive(blade_macros::ShaderData)]
struct Data {
    u: Uniforms,
}

const FORMAT: gpu::TextureFormat = gpu::TextureFormat::Bgra8Unorm;

struct Vulkan {
    context: gpu::Context,
    pipeline: gpu::RenderPipeline,
    encoder: gpu::CommandEncoder,
    target: Option<Target>,
    /// The graphics card stopped answering: nothing it may still be using is touched again.
    stuck: bool,
}

struct Target {
    size: u32,
    texture: gpu::Texture,
    view: gpu::TextureView,
    /// The pixels, where the CPU can read them.
    pixels: gpu::Buffer,
}

impl Vulkan {
    fn new() -> Result<Self, String> {
        let context = unsafe { gpu::Context::init(gpu::ContextDesc::default()) }.map_err(|e| format!("no Vulkan: {e:?}"))?;
        let shader = context.create_shader(gpu::ShaderDesc { source: include_str!("orb.wgsl") });
        let layout = <Data as gpu::ShaderData>::layout();
        let pipeline = context.create_render_pipeline(gpu::RenderPipelineDesc {
            name: "orb",
            data_layouts: &[&layout],
            vertex: shader.at("vs"),
            vertex_fetches: &[],
            primitive: gpu::PrimitiveState::default(),
            depth_stencil: None,
            fragment: Some(shader.at("fs")),
            color_targets: &[FORMAT.into()],
            multisample_state: gpu::MultisampleState::default(),
        });
        let encoder = context.create_command_encoder(gpu::CommandEncoderDesc { name: "orb", buffer_count: 1 });
        Ok(Self { context, pipeline, encoder, target: None, stuck: false })
    }

    fn make_target(&self, size: u32) -> Target {
        let texture = self.context.create_texture(gpu::TextureDesc {
            name: "orb",
            format: FORMAT,
            size: gpu::Extent { width: size, height: size, depth: 1 },
            array_layer_count: 1,
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            usage: gpu::TextureUsage::TARGET | gpu::TextureUsage::COPY,
            external: None,
        });
        let view = self.context.create_texture_view(texture, gpu::TextureViewDesc {
            name: "orb",
            format: FORMAT,
            dimension: gpu::ViewDimension::D2,
            subresources: &Default::default(),
        });
        let pixels = self.context.create_buffer(gpu::BufferDesc { name: "orb", size: size as u64 * size as u64 * 4, memory: gpu::Memory::Shared });
        Target { size, texture, view, pixels }
    }

    fn render(&mut self, size: u32, u: &Uniforms) -> Vec<u8> {
        let bytes = size as usize * size as usize * 4;
        if self.stuck {
            return vec![0; bytes];
        }
        let fresh = self.target.as_ref().is_none_or(|t| t.size != size);
        if fresh {
            if let Some(old) = self.target.take() {
                self.context.destroy_texture_view(old.view);
                self.context.destroy_texture(old.texture);
                self.context.destroy_buffer(old.pixels);
            }
            self.target = Some(self.make_target(size));
        }
        let target = self.target.as_ref().unwrap();
        self.encoder.start();
        if fresh {
            self.encoder.init_texture(target.texture);
        }
        {
            let colors = [gpu::RenderTarget {
                view: target.view,
                init_op: gpu::InitOp::Clear(gpu::TextureColor::TransparentBlack),
                finish_op: gpu::FinishOp::Store,
            }];
            let mut pass = self.encoder.render("orb", gpu::RenderTargetSet { colors: &colors, depth_stencil: None });
            let mut draw = pass.with(&self.pipeline);
            draw.bind(0, &Data { u: *u });
            draw.draw(0, 3, 0, 1);
        }
        self.encoder.transfer("orb").copy_texture_to_buffer(
            target.texture.into(),
            target.pixels.into(),
            size * 4,
            gpu::Extent { width: size, height: size, depth: 1 },
        );
        let done = self.context.submit(&mut self.encoder);
        if !self.context.wait_for(&done, 1000) {
            crate::store::log("orb: the graphics card stopped answering");
            self.stuck = true;
            return vec![0; bytes];
        }
        unsafe { std::slice::from_raw_parts(target.pixels.data(), bytes) }.to_vec()
    }
}

/// The one Vulkan device, shared by the overlay, Home and the welcome window.
pub struct Gpu(&'static Mutex<Vulkan>);

impl Gpu {
    pub fn new() -> Result<Self, String> {
        static ONE: OnceLock<Result<Mutex<Vulkan>, String>> = OnceLock::new();
        ONE.get_or_init(|| Vulkan::new().map(Mutex::new)).as_ref().map(Self).map_err(Clone::clone)
    }

    /// Render one frame off screen and return BGRA bytes, premultiplied.
    pub fn snapshot(&self, size: u64, u: &Uniforms) -> Vec<u8> {
        self.0.lock().unwrap().render(size as u32, u)
    }
}
