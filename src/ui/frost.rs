use super::theme::TINT;
use eframe::{
    egui::{self, epaint::RectShape, Color32, LayerId, Order, Rect, Shape, TextureId},
    egui_wgpu::{RenderState, ScreenDescriptor},
    wgpu,
};

const SCALE: f32 = 0.2;
const OUTPUT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

struct Targets {
    size: [u32; 2],
    scene: wgpu::TextureView,
    blurred: wgpu::TextureView,
    group: wgpu::BindGroup,
    id: TextureId,
}

#[derive(Default)]
pub(super) struct Frost {
    pipeline: Option<wgpu::RenderPipeline>,
    targets: Option<Targets>,
}

impl Frost {
    fn prepare(&mut self, rs: &RenderState, size: [u32; 2]) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let device = &rs.device;
        let pipeline = self.pipeline.get_or_insert_with(|| {
            let shader = device.create_shader_module(wgpu::include_wgsl!("frost.wgsl"));
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Overlay diffusion"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    targets: &[Some(OUTPUT.into())],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                multisample: Default::default(),
                depth_stencil: None,
                multiview: None,
                cache: None,
            })
        });
        let surface = |format: wgpu::TextureFormat| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Overlay backdrop"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[format.add_srgb_suffix()],
            })
        };
        // egui 0.31 writes gamma values even on a non-sRGB swap chain.
        let source = surface(rs.target_format);
        let scene = source.create_view(&Default::default());
        let input = source.create_view(&wgpu::TextureViewDescriptor {
            format: Some(rs.target_format.add_srgb_suffix()),
            ..Default::default()
        });
        let blurred = surface(OUTPUT).create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Overlay backdrop input"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&input),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let mut renderer = rs.renderer.write();
        let id = if let Some(old) = &self.targets {
            renderer.update_egui_texture_from_wgpu_texture(
                device,
                &blurred,
                wgpu::FilterMode::Linear,
                old.id,
            );
            old.id
        } else {
            renderer.register_native_texture(device, &blurred, wgpu::FilterMode::Linear)
        };
        self.targets = Some(Targets {
            size,
            scene,
            blurred,
            group,
            id,
        });
    }

    pub(super) fn composite(&mut self, ctx: &egui::Context, rs: &RenderState) {
        // Normal playback has no floating layers: leave the video path untouched.
        let layers = ctx.memory(|m| {
            m.layer_ids()
                .filter(|l| l.order != Order::Background)
                .collect::<Vec<_>>()
        });
        if layers.is_empty() {
            return;
        }
        let mut panels = Vec::new();
        ctx.graphics(|g| {
            for layer in layers {
                let Some(list) = g.get(layer) else { continue };
                for (i, s) in list.all_entries().enumerate() {
                    // Frame paints the shadow and fill as a pair, in that order.
                    let Shape::Vec(parts) = &s.shape else {
                        continue;
                    };
                    let Some(Shape::Rect(frame)) = parts.last() else {
                        continue;
                    };
                    if frame.fill == TINT {
                        panels.push((layer, egui::layers::ShapeIdx(i), frame.rect));
                    }
                }
            }
        });
        if panels.is_empty() {
            return;
        }
        let screen = ctx.screen_rect();
        let size = [
            (screen.width() * SCALE).ceil() as u32,
            (screen.height() * SCALE).ceil() as u32,
        ];
        if size.contains(&0) || rs.renderer.read().texture(&TextureId::default()).is_none() {
            return;
        }
        let mut shapes = Vec::new();
        ctx.graphics(|g| {
            if let Some(list) = g.get(LayerId::background()) {
                for s in list.all_entries() {
                    let bounds = s.shape.visual_bounding_rect().intersect(s.clip_rect);
                    if panels
                        .iter()
                        .any(|(_, _, r)| r.expand(24.0).intersects(bounds))
                    {
                        shapes.push(s.clone());
                    }
                }
            }
        });
        self.prepare(rs, size);
        let t = self.targets.as_ref().unwrap();
        let jobs = ctx.tessellate(shapes, SCALE);
        let mut encoder = rs.device.create_command_encoder(&Default::default());
        let descriptor = ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: SCALE,
        };
        let mut renderer = rs.renderer.write();
        let buffers =
            renderer.update_buffers(&rs.device, &rs.queue, &mut encoder, &jobs, &descriptor);
        let attachment = |view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })
        };
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Overlay scene"),
                color_attachments: &[attachment(&t.scene)],
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &jobs, &descriptor);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Overlay diffusion"),
                color_attachments: &[attachment(&t.blurred)],
                ..Default::default()
            });
            pass.set_pipeline(self.pipeline.as_ref().unwrap());
            pass.set_bind_group(0, &t.group, &[]);
            pass.draw(0..3, 0..1);
        }
        rs.queue
            .submit(buffers.into_iter().chain([encoder.finish()]));
        drop(renderer);
        let extent = egui::vec2(size[0] as f32, size[1] as f32) / SCALE;
        ctx.graphics_mut(|g| {
            for (layer, index, r) in panels {
                g.entry(layer).mutate_shape(index, |s| {
                    let Shape::Vec(parts) = &mut s.shape else {
                        return;
                    };
                    let Some(Shape::Rect(frame)) = parts.last() else {
                        return;
                    };
                    let uv = Rect::from_min_max(
                        (r.min.to_vec2() / extent).to_pos2(),
                        (r.max.to_vec2() / extent).to_pos2(),
                    );
                    let image = RectShape::filled(r, frame.corner_radius, Color32::WHITE)
                        .with_texture(t.id, uv);
                    parts.insert(parts.len() - 1, Shape::Rect(image));
                });
            }
        });
    }
}
