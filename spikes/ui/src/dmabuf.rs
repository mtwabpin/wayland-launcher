//! GPUI Fast only: show a texture of our GL renderer without its pixels ever reaching the CPU.
//!
//! GPUI Fast lets an application draw on GPUI's own wgpu device into a texture GPUI then samples
//! (`WgpuDynamicTexture`). So: import the GL texture as a dmabuf into that device, and copy it over with one
//! small draw on the GPU. Standard GPUI keeps its device private, so this has no counterpart there.

use crate::gl::Exported;
use anyhow::{Context as _, Result};
use gpui_kit::{Bounds, DevicePixels, Pixels, Size, Window};
use gpui_renderer_wgpu::{
    WgpuDynamicTexture, wgpu,
    wgpu::hal::{self, api::Vulkan},
    wgpu_context,
};
use std::rc::Rc;

const BLIT: &str = "
@group(0) @binding(0) var picture: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
  return vec4(f32(i & 1u) * 4. - 1., f32(i >> 1u) * 4. - 1., 0., 1.);
}
@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
  // GL counts rows from the bottom.
  let rows = i32(textureDimensions(picture).y);
  return textureLoad(picture, vec2(i32(p.x), rows - 1 - i32(p.y)), 0);
}";

pub struct Shared {
    target: Rc<WgpuDynamicTexture>,
    pipeline: wgpu::RenderPipeline,
    groups: Vec<wgpu::BindGroup>,
    device: std::sync::Arc<wgpu::Device>,
    queue: std::sync::Arc<wgpu::Queue>,
}

impl Shared {
    pub fn import(textures: [Exported; 2], size: Size<DevicePixels>) -> Result<Self> {
        let context = wgpu_context().context("no wgpu context yet")?;
        let device = context.device.clone();
        let extent = wgpu::Extent3d { width: size.width.0 as u32, height: size.height.0 as u32, depth_or_array_layers: 1 };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let shader = device
            .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("card"), source: wgpu::ShaderSource::Wgsl(BLIT.into()) });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("card"),
            layout: None,
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(context.color_texture_format().into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let layout = pipeline.get_bind_group_layout(0);
        let mut groups = Vec::new();
        for texture in textures {
            println!("dmabuf modifier={:#x} stride={} offset={}", texture.modifier, texture.stride, texture.offset);
            // SAFETY: the descriptor matches the texture made in `gl.rs` (RGBA8, one level), and the layout is the one
            // EGL reported for this file descriptor. GL finished writing before a picture is shown (a fence).
            let imported = unsafe {
                let raw = device.as_hal::<Vulkan>().context("GPUI is not on Vulkan")?;
                let raw = raw.texture_from_dmabuf_fd(
                    texture.fd,
                    &hal::TextureDescriptor {
                        label: Some("card"),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::wgt::TextureUses::RESOURCE,
                        memory_flags: hal::MemoryFlags::empty(),
                        texture_binding_view_dimension: None,
                        view_formats: vec![],
                    },
                    texture.modifier,
                    texture.stride as u64,
                    texture.offset as u64,
                )?;
                device.create_texture_from_hal::<Vulkan>(
                    raw,
                    &wgpu::TextureDescriptor {
                        label: Some("card"),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        texture_binding_view_dimension: None,
                        view_formats: &[],
                    },
                    wgpu::wgt::TextureUses::UNINITIALIZED,
                    true,
                )
            };
            groups.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("card"),
                layout: &layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&imported.create_view(&Default::default())),
                }],
            }));
        }
        Ok(Self { target: Rc::new(context.create_dynamic_texture(size)?), pipeline, groups, device, queue: context.queue.clone() })
    }

    /// Copies one of the two textures into the one GPUI samples, on the GPU.
    pub fn show(&self, index: usize, window: &mut Window) -> Result<()> {
        self.target.render(window, |view| {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("card"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.groups[index], &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            self.queue.submit([encoder.finish()]);
            Ok(())
        })
    }

    pub fn painter(&self) -> Painter {
        Painter(self.target.clone())
    }
}

pub struct Painter(Rc<WgpuDynamicTexture>);

impl Painter {
    pub fn paint(&self, window: &mut Window, bounds: Bounds<Pixels>) -> Result<()> {
        self.0.paint(window, bounds)
    }
}
