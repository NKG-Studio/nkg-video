use eframe::{egui, egui_wgpu::RenderState, wgpu};
use std::{
    ffi::c_void,
    sync::{Arc, OnceLock},
};
use windows::{
    core::Interface,
    Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12Resource},
};

unsafe extern "C" {
    fn nkg_gpu_frame_close(frame: *mut c_void);
    fn nkg_gpu_frame_recycle(frame: *mut c_void);
    fn nkg_gpu_resource(frame: *mut c_void) -> *mut c_void;
    fn nkg_gpu_wait(frame: *mut c_void, queue: *mut c_void) -> i32;
}
#[derive(Debug)]
pub struct Device(pub ID3D12Device);
impl Device {
    pub fn from_wgpu(device: &wgpu::Device) -> Option<Arc<Self>> {
        unsafe {
            device.as_hal::<wgpu::hal::api::Dx12, _, _>(|d| {
                d.map(|d| Arc::new(Self(d.raw_device().clone())))
            })
        }
    }
    pub fn raw(&self) -> *mut c_void {
        self.0.as_raw()
    }
}
struct Handle(*mut c_void);
// Owns only COM resources and a mutex-protected pool; never the decoder context.
unsafe impl Send for Handle {}
impl Handle {
    fn recycle(self) {
        unsafe { nkg_gpu_frame_recycle(self.0) };
        std::mem::forget(self);
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { nkg_gpu_frame_close(self.0) };
    }
}
pub struct Frame {
    handle: Option<Handle>,
    texture: OnceLock<wgpu::Texture>,
    queue: OnceLock<wgpu::Queue>,
}
// Immutable, owned COM resources. Only the owning decoder produces a frame;
// after publication, consumers only reference resources and enqueue fence waits.
unsafe impl Send for Frame {}
unsafe impl Sync for Frame {}
impl Frame {
    pub unsafe fn from_raw(handle: *mut c_void) -> Self {
        Self {
            handle: Some(Handle(handle)),
            texture: OnceLock::new(),
            queue: OnceLock::new(),
        }
    }
    // Keep this Frame alive until all commands using its texture have been submitted.
    // Display does so through Player::raw; cached/history frames retain their own Arc.
    pub fn texture(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
    ) -> Result<&wgpu::Texture, String> {
        if self.queue.get_or_init(|| queue.clone()) != queue {
            return Err("GPU frame used with a different queue".into());
        }
        let handle = self.handle.as_ref().unwrap().0;
        let ready = unsafe {
            device.as_hal::<wgpu::hal::api::Dx12, _, _>(|d| {
                d.is_some_and(|d| nkg_gpu_wait(handle, d.raw_queue().as_raw()) == 0)
            })
        };
        if !ready {
            return Err("GPU shared fence wait failed".into());
        }
        Ok(self.texture.get_or_init(|| {
            let size = wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            let format = wgpu::TextureFormat::Bgra8UnormSrgb;
            unsafe {
                let resource = ID3D12Resource::from_raw(nkg_gpu_resource(handle));
                let native = wgpu::hal::dx12::Device::texture_from_raw(
                    resource,
                    format,
                    wgpu::TextureDimension::D2,
                    size,
                    1,
                    1,
                );
                device.create_texture_from_hal::<wgpu::hal::api::Dx12>(
                    native,
                    &wgpu::TextureDescriptor {
                        label: Some("Video GPU frame"),
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                        view_formats: &[],
                    },
                )
            }
        }))
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        let handle = self.handle.take().unwrap();
        if let Some(queue) = self.queue.get() {
            // wgpu retains submitted resources; the native handle retains the surface.
            // Do not capture a wgpu object in its queue callback (a shutdown cycle).
            drop(self.texture.take());
            queue.on_submitted_work_done(move || {
                handle.recycle();
            });
            // If the callback is discarded, Handle::drop destroys instead of recycling.
        } else {
            handle.recycle();
        }
    }
}

struct VideoPass {
    output: wgpu::Texture,
    view: wgpu::TextureView,
    pipeline: wgpu::RenderPipeline,
    parameters: wgpu::Buffer,
    exposure: std::cell::Cell<f32>,
}
impl VideoPass {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        Self::with_shader(
            device,
            width,
            height,
            include_str!("alpha.wgsl"),
            bytemuck::bytes_of(&1.0f32),
        )
    }
    fn with_shader(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        shader: &str,
        parameters: &[u8],
    ) -> Self {
        let descriptor = wgpu::TextureDescriptor {
            label: Some("Processed video"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        };
        let output = device.create_texture(&descriptor);
        let view = output.create_view(&Default::default());
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Video processing shader"),
            source: wgpu::ShaderSource::Wgsl(shader.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Video processing"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: descriptor.format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        use wgpu::util::DeviceExt;
        let parameters = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Video processing parameters"),
            contents: parameters,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        Self {
            output,
            view,
            pipeline,
            parameters,
            exposure: std::cell::Cell::new(0.0),
        }
    }
    fn bind(&self, device: &wgpu::Device, input: &wgpu::Texture) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Video processing input"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &input.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.parameters.as_entire_binding(),
                },
            ],
        })
    }
    fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bind: &wgpu::BindGroup,
        exposure: f32,
    ) {
        if self.exposure.get() != exposure {
            queue.write_buffer(&self.parameters, 0, bytemuck::bytes_of(&exposure.exp2()));
            self.exposure.set(exposure);
        }
        self.draw(device, queue, bind);
    }
    fn draw(&self, device: &wgpu::Device, queue: &wgpu::Queue, bind: &wgpu::BindGroup) {
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);
    }
}

struct SoftwareUpload {
    input: wgpu::Texture,
    bind: wgpu::BindGroup,
    pass: VideoPass,
}
impl SoftwareUpload {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let pass = VideoPass::new(device, width, height);
        let input = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Software video upload"),
            size: pass.output.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bind = pass.bind(device, &input);
        Self { input, bind, pass }
    }
    fn upload(&self, device: &wgpu::Device, queue: &wgpu::Queue, rgba: &[u8], exposure: f32) {
        self.write(queue, rgba);
        self.pass.render(device, queue, &self.bind, exposure);
    }
    fn write(&self, queue: &wgpu::Queue, rgba: &[u8]) {
        queue.write_texture(
            self.input.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(self.input.width() * 4),
                rows_per_image: None,
            },
            self.input.size(),
        );
    }
}

pub struct Display {
    pub state: RenderState,
    pub id: Option<egui::TextureId>,
    software: Option<SoftwareUpload>,
    exposure_pass: Option<VideoPass>,
    pub exposure: f32,
    pub region: Option<crate::region::Region>,
    region_pass: Option<VideoPass>,
    region_parameters: Option<[f32; 12]>,
}
impl Display {
    pub fn new(state: RenderState) -> Self {
        Self {
            state,
            id: None,
            software: None,
            exposure_pass: None,
            exposure: 0.0,
            region: None,
            region_pass: None,
            region_parameters: None,
        }
    }
    pub fn show_rgba(&mut self, rgba: &[u8], width: usize, height: usize) -> Result<(), String> {
        let limit = self.state.device.limits().max_texture_dimension_2d as usize;
        if width == 0
            || height == 0
            || width > limit
            || height > limit
            || rgba.len() != width * height * 4
        {
            return Err("Invalid software video texture dimensions or pixels".into());
        }
        if self
            .software
            .as_ref()
            .is_none_or(|s| s.input.width() != width as u32 || s.input.height() != height as u32)
        {
            self.software = Some(SoftwareUpload::new(
                &self.state.device,
                width as u32,
                height as u32,
            ));
        }
        let upload = self.software.as_ref().unwrap();
        upload.upload(&self.state.device, &self.state.queue, rgba, self.exposure);
        let texture = upload.pass.output.clone();
        let view = self.region_view(&texture, width, height)?;
        self.show_view(&view);
        Ok(())
    }
    pub fn show(&mut self, frame: &Frame, width: usize, height: usize) -> Result<(), String> {
        let texture = frame.texture(
            &self.state.device,
            &self.state.queue,
            width as u32,
            height as u32,
        )?;
        let texture = if self.exposure != 0.0 {
            if self
                .exposure_pass
                .as_ref()
                .is_none_or(|p| p.output.size() != texture.size())
            {
                self.exposure_pass = Some(VideoPass::new(
                    &self.state.device,
                    width as u32,
                    height as u32,
                ));
            }
            let pass = self.exposure_pass.as_ref().unwrap();
            let bind = pass.bind(&self.state.device, texture);
            pass.render(&self.state.device, &self.state.queue, &bind, self.exposure);
            pass.output.clone()
        } else {
            texture.clone()
        };
        let view = self.region_view(&texture, width, height)?;
        self.show_view(&view);
        Ok(())
    }
    pub fn effects_enabled(&self) -> bool {
        self.exposure != 0.0 || self.region.is_some()
    }
    fn region_view(
        &mut self,
        input: &wgpu::Texture,
        width: usize,
        height: usize,
    ) -> Result<wgpu::TextureView, String> {
        let Some(region) = self.region else {
            self.region_pass = None;
            self.region_parameters = None;
            return Ok(input.create_view(&Default::default()));
        };
        let size = region.output_size(
            width,
            height,
            self.state.device.limits().max_texture_dimension_2d,
        )?;
        let parameters = region.parameters(size);
        if self
            .region_pass
            .as_ref()
            .is_none_or(|p| p.output.width() != size[0] || p.output.height() != size[1])
        {
            self.region_pass = Some(VideoPass::with_shader(
                &self.state.device,
                size[0],
                size[1],
                include_str!("region.wgsl"),
                bytemuck::cast_slice(&parameters),
            ));
            self.region_parameters = Some(parameters);
        }
        let pass = self.region_pass.as_ref().unwrap();
        if self.region_parameters != Some(parameters) {
            self.state
                .queue
                .write_buffer(&pass.parameters, 0, bytemuck::cast_slice(&parameters));
            self.region_parameters = Some(parameters);
        }
        pass.draw(
            &self.state.device,
            &self.state.queue,
            &pass.bind(&self.state.device, input),
        );
        Ok(pass.output.create_view(&Default::default()))
    }
    fn show_view(&mut self, view: &wgpu::TextureView) {
        let mut renderer = self.state.renderer.write();
        if let Some(id) = self.id {
            renderer.update_egui_texture_from_wgpu_texture(
                &self.state.device,
                view,
                wgpu::FilterMode::Linear,
                id,
            );
        } else {
            self.id = Some(renderer.register_native_texture(
                &self.state.device,
                view,
                wgpu::FilterMode::Linear,
            ));
        }
    }
    pub fn clear(&mut self) {
        if let Some(id) = self.id.take() {
            self.state.renderer.write().free_texture(&id);
        }
        self.software = None;
        self.exposure_pass = None;
        self.region_pass = None;
        self.region_parameters = None;
    }
}
impl Drop for Display {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    unsafe extern "C" {
        fn nkg_gpu_frame_allocations(frame: *mut c_void) -> u64;
    }
    fn read_rgba(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Vec<u8> {
        let stride = (texture.width() * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: stride as u64 * texture.height() as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
        device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();
        let mapped = buffer.slice(..).get_mapped_range();
        let pixels = mapped
            .chunks_exact(stride as usize)
            .flat_map(|row| row[..texture.width() as usize * 4].iter().copied())
            .collect();
        drop(mapped);
        buffer.unmap();
        pixels
    }
    #[test]
    #[ignore = "requires Direct3D 12"]
    fn region_resampling_pixels_reuse_and_reset() {
        use crate::region::Region;
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
                .unwrap();
        let renderer = eframe::egui_wgpu::Renderer::new(
            &device,
            wgpu::TextureFormat::Bgra8Unorm,
            None,
            1,
            false,
        );
        let mut display = Display::new(RenderState {
            adapter,
            available_adapters: Vec::new(),
            device: device.clone(),
            queue: queue.clone(),
            target_format: wgpu::TextureFormat::Bgra8Unorm,
            renderer: Arc::new(egui::mutex::RwLock::new(renderer)),
        });
        let pixels: Vec<u8> = (0..8)
            .flat_map(|y| {
                (0..8).flat_map(move |x| [x * 30, y * 30, 180, if x < 4 { 0 } else { 192 }])
            })
            .collect();
        display.show_rgba(&pixels, 8, 8).unwrap();
        let original = read_rgba(
            &device,
            &queue,
            &display.software.as_ref().unwrap().pass.output,
        );
        let id = display.id;
        let crop = Region {
            corners: [[2.0, 1.0], [6.0, 1.0], [2.0, 7.0], [6.0, 7.0]],
            scale: 1.0,
        };
        let skew = Region {
            corners: [[1.0, 0.0], [7.0, 1.0], [0.0, 7.0], [8.0, 8.0]],
            scale: 1.0,
        };
        let decode = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let encode = |v: f32| {
            let v = if v <= 0.0031308 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            (v * 255.0).round() as u8
        };
        for region in [
            crop,
            Region { scale: 0.5, ..crop },
            Region { scale: 2.0, ..crop },
            skew,
        ] {
            display.region = Some(region);
            display.show_rgba(&pixels, 8, 8).unwrap();
            let output = display.region_pass.as_ref().unwrap().output.clone();
            let size = region.output_size(8, 8, 8192).unwrap();
            assert_eq!([output.width(), output.height()], size);
            let actual = read_rgba(&device, &queue, &output);
            for y in 0..size[1] {
                for x in 0..size[0] {
                    let u = (x as f32 + 0.5) / size[0] as f32;
                    let v = (y as f32 + 0.5) / size[1] as f32;
                    let [tl, tr, bl, br] = region.corners;
                    let p: [f32; 2] = std::array::from_fn(|i| {
                        (tl[i] * (1.0 - u) + tr[i] * u) * (1.0 - v)
                            + (bl[i] * (1.0 - u) + br[i] * u) * v
                            - 0.5
                    });
                    let base = [p[0].floor() as i32, p[1].floor() as i32];
                    let weight = [p[0] - p[0].floor(), p[1] - p[1].floor()];
                    for c in 0..4 {
                        let mut expected = 0.0;
                        for dy in 0..2 {
                            for dx in 0..2 {
                                let index = (((base[1] + dy).clamp(0, 7) * 8
                                    + (base[0] + dx).clamp(0, 7))
                                    * 4) as usize
                                    + c;
                                let sample = if c == 3 {
                                    original[index] as f32 / 255.0
                                } else {
                                    decode(original[index])
                                };
                                expected += sample
                                    * if dx == 0 { 1.0 - weight[0] } else { weight[0] }
                                    * if dy == 0 { 1.0 - weight[1] } else { weight[1] };
                            }
                        }
                        let expected = if c == 3 {
                            (expected * 255.0).round() as u8
                        } else {
                            encode(expected)
                        };
                        let actual = actual[((y * size[0] + x) * 4) as usize + c];
                        assert!(
                            actual.abs_diff(expected) <= 2,
                            "{region:?} ({x},{y}) channel {c}: {actual} != {expected}"
                        );
                    }
                }
            }
            display.show_rgba(&pixels, 8, 8).unwrap();
            assert_eq!(display.region_pass.as_ref().unwrap().output, output);
            assert_eq!(display.id, id);
        }
        // Same output size but different coordinates must update the uniform.
        display.region = Some(crop);
        display.show_rgba(&pixels, 8, 8).unwrap();
        let output = display.region_pass.as_ref().unwrap().output.clone();
        let before = read_rgba(&device, &queue, &output);
        let mut moved = crop;
        for p in &mut moved.corners {
            p[0] += 1.0;
        }
        display.region = Some(moved);
        display.exposure = 0.5;
        display.show_rgba(&pixels, 8, 8).unwrap();
        assert_eq!(display.region_pass.as_ref().unwrap().output, output);
        assert_ne!(read_rgba(&device, &queue, &output), before);
        display.region = None;
        display.exposure = 0.0;
        display.show_rgba(&pixels, 8, 8).unwrap();
        assert!(display.region_pass.is_none());
        assert_eq!(
            read_rgba(
                &device,
                &queue,
                &display.software.as_ref().unwrap().pass.output
            ),
            original
        );
        assert_eq!(display.id, id);
        assert!(!display.effects_enabled());
    }

    #[test]
    #[ignore = "GPU alpha validation and software playback; NKG_BENCH_VIDEO, NKG_BENCH_CPU_ALPHA"]
    fn software_upload_and_render() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
                .unwrap();
        let renderer = eframe::egui_wgpu::Renderer::new(
            &device,
            wgpu::TextureFormat::Bgra8Unorm,
            None,
            1,
            false,
        );
        let mut display = Display::new(RenderState {
            adapter,
            available_adapters: Vec::new(),
            device: device.clone(),
            queue: queue.clone(),
            target_format: wgpu::TextureFormat::Bgra8Unorm,
            renderer: Arc::new(egui::mutex::RwLock::new(renderer)),
        });
        // All 256 alpha values and color values, including nonzero RGB at alpha=0.
        let pixels: Vec<u8> = (0..=255u8)
            .flat_map(|a| (0..=255u8).flat_map(move |v| [v, 255 - v, v / 2, a]))
            .collect();
        display.show_rgba(&pixels, 256, 256).unwrap();
        let actual = read_rgba(
            &device,
            &queue,
            &display.software.as_ref().unwrap().pass.output,
        );
        for (rgba, result) in pixels.chunks_exact(4).zip(actual.chunks_exact(4)) {
            let expected =
                egui::Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3])
                    .to_array();
            for c in 0..4 {
                assert!(
                    expected[c].abs_diff(result[c]) <= 1,
                    "alpha mismatch: {rgba:?} -> {result:?}, expected {expected:?}"
                );
            }
        }
        assert!(display.show_rgba(&[], 256, 256).is_err());
        display.clear();
        let path = std::env::var_os("NKG_BENCH_VIDEO")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "test-media/prores-alpha.mov".into());
        let media = crate::media::Media::probe(&path).unwrap();
        let video = crate::media::Video::start(&media, 0.0, false).unwrap();
        let first = video
            .frames
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        let legacy = std::env::var_os("NKG_BENCH_CPU_ALPHA").is_some();
        let mut image = Arc::new(egui::ColorImage {
            size: [0, 0],
            pixels: Vec::new(),
        });
        let renderer_handle = display.state.renderer.clone();
        let mut prepare = |frame: &crate::media::Frame| {
            if legacy {
                frame.write_image(&media, Arc::get_mut(&mut image).unwrap());
                display.state.renderer.write().update_texture(
                    &device,
                    &queue,
                    egui::TextureId::Managed(0),
                    &egui::epaint::ImageDelta::full(image.clone(), egui::TextureOptions::LINEAR),
                );
                egui::TextureId::Managed(0)
            } else {
                display
                    .show_rgba(&frame.rgba, media.width, media.height)
                    .unwrap();
                display.id.unwrap()
            }
        };
        let id = prepare(&first);
        let size = wgpu::Extent3d {
            width: media.width as u32,
            height: media.height as u32,
            depth_or_array_layers: 1,
        };
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Software playback test"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = output.create_view(&Default::default());
        let rect = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(media.width as f32, media.height as f32),
        );
        let mut mesh = egui::Mesh::with_texture(id);
        mesh.add_rect_with_uv(
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        let jobs = [egui::ClippedPrimitive {
            clip_rect: rect,
            primitive: egui::epaint::Primitive::Mesh(mesh),
        }];
        let screen = eframe::egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.width, size.height],
            pixels_per_point: 1.0,
        };
        device.poll(wgpu::Maintain::Wait);
        let begin = std::time::Instant::now();
        let mut count = 0;
        let mut waits = std::time::Duration::ZERO;
        let mut uploads = std::time::Duration::ZERO;
        loop {
            let start = std::time::Instant::now();
            let frame = match video
                .frames
                .recv_timeout(std::time::Duration::from_secs(10))
            {
                Ok(frame) => frame.unwrap(),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(e) => panic!("{e}"),
            };
            waits += start.elapsed();
            let start = std::time::Instant::now();
            assert_eq!(prepare(&frame), id);
            uploads += start.elapsed();
            let mut renderer = renderer_handle.write();
            let mut encoder = device.create_command_encoder(&Default::default());
            let callbacks = renderer.update_buffers(&device, &queue, &mut encoder, &jobs, &screen);
            {
                let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
            }
            queue.submit(callbacks.into_iter().chain([encoder.finish()]));
            count += 1;
            if count == 300 {
                break;
            }
        }
        device.poll(wgpu::Maintain::Wait);
        let elapsed = begin.elapsed();
        assert!(count > 0);
        println!("alpha={} {count} frames: {:.3}ms {:.1}fps wait={waits:?} prepare+upload={uploads:?}; includes GPU completion, excludes presentation",
            if legacy { "CPU" } else { "GPU" }, elapsed.as_secs_f64()*1000.0, count as f64/elapsed.as_secs_f64());
    }
    #[test]
    #[ignore = "requires DX12 hardware"]
    fn exposure_preserves_alpha_edges_and_toggle() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
                .unwrap();
        let renderer = eframe::egui_wgpu::Renderer::new(
            &device,
            wgpu::TextureFormat::Bgra8Unorm,
            None,
            1,
            false,
        );
        let mut display = Display::new(RenderState {
            adapter,
            available_adapters: Vec::new(),
            device: device.clone(),
            queue: queue.clone(),
            target_format: wgpu::TextureFormat::Bgra8Unorm,
            renderer: Arc::new(egui::mutex::RwLock::new(renderer)),
        });
        let pixels: Vec<u8> = (0..16)
            .flat_map(|y| {
                (0..16).flat_map(move |x| {
                    if x < 8 {
                        let noise = if (x + y) % 2 == 0 { 0 } else { 12 };
                        [180 + noise, 120 + noise, 95 + noise, 255]
                    } else {
                        [0, 0, 255, 255]
                    }
                })
            })
            .collect();
        display.show_rgba(&pixels, 16, 16).unwrap();
        let id = display.id;
        let original = read_rgba(
            &device,
            &queue,
            &display.software.as_ref().unwrap().pass.output,
        );
        display.exposure = 1.0;
        display.show_rgba(&pixels, 16, 16).unwrap();
        let exposed = read_rgba(
            &device,
            &queue,
            &display.software.as_ref().unwrap().pass.output,
        );
        assert!(
            exposed[0] > original[0],
            "positive exposure should brighten"
        );
        assert!(display.effects_enabled());
        // Hardware frames use BGRA sRGB input; verify identical shader behavior.
        let bgra = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8UnormSrgb,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let bgra_pixels: Vec<u8> = pixels
            .chunks_exact(4)
            .flat_map(|p| [p[2], p[1], p[0], p[3]])
            .collect();
        queue.write_texture(
            bgra.as_image_copy(),
            &bgra_pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(64),
                rows_per_image: None,
            },
            bgra.size(),
        );
        let pass = VideoPass::new(&device, 16, 16);
        pass.render(
            &device,
            &queue,
            &pass.bind(&device, &bgra),
            display.exposure,
        );
        assert_eq!(exposed, read_rgba(&device, &queue, &pass.output));
        let output = display.software.as_ref().unwrap().pass.output.clone();
        display.exposure = 0.4;
        display.show_rgba(&pixels, 16, 16).unwrap();
        assert_eq!(
            output,
            display.software.as_ref().unwrap().pass.output,
            "exposure adjustments must reuse the output texture"
        );
        pass.render(
            &device,
            &queue,
            &pass.bind(&device, &bgra),
            display.exposure,
        );
        assert_eq!(
            read_rgba(&device, &queue, &output),
            read_rgba(&device, &queue, &pass.output)
        );
        display.exposure = 0.0;
        assert!(!display.effects_enabled());
        display.show_rgba(&pixels, 16, 16).unwrap();
        assert_eq!(display.id, id);
        assert_eq!(
            original,
            read_rgba(
                &device,
                &queue,
                &display.software.as_ref().unwrap().pass.output
            )
        );
        display.exposure = 1.0;
        let alpha: Vec<u8> = (0..=255u8).flat_map(|a| [180, 120, 95, a]).collect();
        display.show_rgba(&alpha, 256, 1).unwrap();
        let result = read_rgba(
            &device,
            &queue,
            &display.software.as_ref().unwrap().pass.output,
        );
        assert_eq!(&result[..4], &[0, 0, 0, 0]);
        for (a, p) in result.chunks_exact(4).enumerate() {
            assert_eq!(p[3], a as u8);
        }
        // Hidden RGB at alpha=0 must have no influence on a neighboring pixel.
        display
            .show_rgba(&[180, 120, 95, 128, 255, 0, 0, 0], 2, 1)
            .unwrap();
        let edge = read_rgba(
            &device,
            &queue,
            &display.software.as_ref().unwrap().pass.output,
        );
        display.show_rgba(&[180, 120, 95, 128], 1, 1).unwrap();
        let single = read_rgba(
            &device,
            &queue,
            &display.software.as_ref().unwrap().pass.output,
        );
        assert_eq!(&edge[..4], &single);
        display.clear();
        assert!(display.id.is_none());
        assert!(display.software.is_none());
        assert!(
            display.effects_enabled(),
            "selection should survive opening another video"
        );
    }

    #[test]
    #[ignore = "requires DX12 hardware; validates exposure and measures 1080p processing"]
    fn exposure_pixels_and_performance() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .unwrap();
        println!("Adapter: {:?}", adapter.get_info());
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
                .unwrap();
        let pixels: Vec<u8> = (0..=255u8).flat_map(|a| [100, 140, 180, a]).collect();
        let upload = SoftwareUpload::new(&device, 256, 1);
        // Independent expected encoded RGB, before linear-light alpha premultiplication.
        for (exposure, expected) in [
            (0.0, [100, 140, 180]),
            (1.0, [200, 255, 255]),
            (-1.0, [50, 70, 90]),
            (2.0, [255, 255, 255]),
            (-2.0, [25, 35, 45]),
            (0.0, [100, 140, 180]),
        ] {
            upload.upload(&device, &queue, &pixels, exposure);
            let actual = read_rgba(&device, &queue, &upload.pass.output);
            for (a, p) in actual.chunks_exact(4).enumerate() {
                let expected = egui::Color32::from_rgba_unmultiplied(
                    expected[0],
                    expected[1],
                    expected[2],
                    a as u8,
                )
                .to_array();
                assert_eq!(p[3], a as u8);
                for c in 0..3 {
                    assert!(
                        p[c].abs_diff(expected[c]) <= 2,
                        "{exposure:?}: alpha={a}, {p:?} != {expected:?}"
                    );
                }
            }
            assert_eq!(&actual[..4], &[0, 0, 0, 0]);
        }
        // Resident texture, reused bind/pipeline/output, no upload or readback in timing.
        let upload = SoftwareUpload::new(&device, 1920, 1080);
        upload.upload(
            &device,
            &queue,
            &[100, 140, 180, 255].repeat(1920 * 1080),
            0.0,
        );
        let mut times = [Vec::new(), Vec::new()];
        for round in 0..5 {
            for index in [round % 2, 1 - round % 2] {
                let exposure = [0.0, 0.3][index];
                upload.pass.render(&device, &queue, &upload.bind, exposure);
                device.poll(wgpu::Maintain::Wait);
                let start = std::time::Instant::now();
                for _ in 0..120 {
                    upload.pass.render(&device, &queue, &upload.bind, exposure);
                }
                device.poll(wgpu::Maintain::Wait);
                times[index].push(start.elapsed().as_secs_f64() * 1000.0 / 120.0);
            }
        }
        for (name, mut times) in ["alpha only", "exposure"].into_iter().zip(times) {
            times.sort_by(f64::total_cmp);
            println!("1080p {name}: median {:.3} ms/frame (5 x 120; CPU submission + GPU completion; excludes decode/upload/presentation)", times[2]);
        }
    }

    #[test]
    #[ignore = "requires DX12 hardware and FFmpeg; optional NKG_BENCH_VIDEO"]
    fn gpu_decode_and_import() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .unwrap();
        println!("Adapter: {:?}", adapter.get_info());
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
                .unwrap();
        let path = std::env::var_os("NKG_BENCH_VIDEO")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "test-media/h264.mp4".into());
        let mut media = crate::media::Media::probe(&path).unwrap();
        let mut cpu = crate::native::Decoder::open(&media, true, false).unwrap();
        let reference = cpu.video().unwrap().unwrap();
        media.gpu_device = Device::from_wgpu(&device);
        assert!(media.gpu_device.is_some());
        let mut decoder = crate::native::Decoder::open(&media, true, false).unwrap();
        let first = decoder.video().unwrap().unwrap();
        assert!(first.rgba.is_empty());
        let texture = first
            .gpu
            .as_ref()
            .unwrap()
            .texture(&device, &queue, media.width as u32, media.height as u32)
            .unwrap();
        let stride = (media.width as u32 * 4).div_ceil(256) * 256;
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("egui test output"),
            size: texture.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = output.create_view(&Default::default());
        let mut renderer =
            eframe::egui_wgpu::Renderer::new(&device, output.format(), None, 1, false);
        let id = renderer.register_native_texture(
            &device,
            &texture.create_view(&Default::default()),
            wgpu::FilterMode::Nearest,
        );
        let rect = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(media.width as f32, media.height as f32),
        );
        let mut mesh = egui::Mesh::with_texture(id);
        mesh.add_rect_with_uv(
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        let jobs = [egui::ClippedPrimitive {
            clip_rect: rect,
            primitive: egui::epaint::Primitive::Mesh(mesh),
        }];
        let screen = eframe::egui_wgpu::ScreenDescriptor {
            size_in_pixels: [media.width as u32, media.height as u32],
            pixels_per_point: 1.0,
        };
        let mut render = |texture: &wgpu::Texture| {
            renderer.update_egui_texture_from_wgpu_texture(
                &device,
                &texture.create_view(&Default::default()),
                wgpu::FilterMode::Nearest,
                id,
            );
            let mut encoder = device.create_command_encoder(&Default::default());
            let callbacks = renderer.update_buffers(&device, &queue, &mut encoder, &jobs, &screen);
            {
                let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
            }
            queue.submit(callbacks.into_iter().chain([encoder.finish()]));
        };
        render(texture);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: stride as u64 * media.height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let verify = |reference: &crate::media::Frame| {
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                output.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride),
                        rows_per_image: None,
                    },
                },
                texture.size(),
            );
            queue.submit([encoder.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
            device.poll(wgpu::Maintain::Wait);
            rx.recv().unwrap().unwrap();
            let bytes = buffer.slice(..).get_mapped_range();
            let mut error = 0u64;
            for y in 0..media.height {
                for x in 0..media.width {
                    let p = y * stride as usize + x * 4;
                    let q = (y * media.width + x) * 4;
                    for c in 0..3 {
                        error += bytes[p + 2 - c].abs_diff(reference.rgba[q + c]) as u64;
                    }
                    assert_eq!(bytes[p + 3], 255);
                }
            }
            let mean = error as f64 / (media.width * media.height * 3) as f64;
            println!("GPU vs CPU mean RGB error: {mean:.3}");
            assert!(mean < 4.0, "GPU conversion mismatch: {mean}");
            drop(bytes);
            buffer.unmap();
        };
        verify(&reference);
        let start = std::time::Instant::now();
        let mut count = 0;
        while let Some(frame) = decoder.video().unwrap() {
            assert!(frame.rgba.is_empty());
            let texture = frame
                .gpu
                .as_ref()
                .unwrap()
                .texture(&device, &queue, media.width as u32, media.height as u32)
                .unwrap();
            render(texture);
            count += 1;
            if count == 300 {
                break;
            }
        }
        device.poll(wgpu::Maintain::Wait);
        println!("GPU decode + conversion + egui render: {count} frames in {:?}, {:.1} fps; excludes presentation",start.elapsed(),count as f64/start.elapsed().as_secs_f64());
        let allocations = unsafe {
            nkg_gpu_frame_allocations(first.gpu.as_ref().unwrap().handle.as_ref().unwrap().0)
        };
        println!(
            "Shared output allocations: {allocations} for {} frames",
            count + 1
        );
        if count < 300 {
            if let Some(total) = media.frame_count {
                assert_eq!(count + 1, total);
            }
        }
        decoder.seek(media.duration * 0.5).unwrap();
        device.poll(wgpu::Maintain::Wait);
        let middle = decoder.video().unwrap().unwrap();
        if count > 0 && media.width * media.height * 4 <= 64 * 1024 * 1024 {
            assert_eq!(
                unsafe {
                    nkg_gpu_frame_allocations(
                        middle.gpu.as_ref().unwrap().handle.as_ref().unwrap().0,
                    )
                },
                allocations,
                "A completed, released surface should be reused after seeking"
            );
        }
        assert!(middle.pts + 0.000001 >= media.duration * 0.5);
        render(
            middle
                .gpu
                .as_ref()
                .unwrap()
                .texture(&device, &queue, media.width as u32, media.height as u32)
                .unwrap(),
        );
        cpu.seek(middle.pts).unwrap();
        verify(&cpu.video().unwrap().unwrap());
        decoder.previous(middle.pts).unwrap();
        let previous = decoder.video().unwrap().unwrap();
        assert!(previous.pts < middle.pts);
        render(
            previous
                .gpu
                .as_ref()
                .unwrap()
                .texture(&device, &queue, media.width as u32, media.height as u32)
                .unwrap(),
        );
        cpu.seek(previous.pts).unwrap();
        verify(&cpu.video().unwrap().unwrap());
        decoder.last(media.duration).unwrap();
        assert!(decoder.video().unwrap().unwrap().gpu.is_some());
        assert!(decoder.video().unwrap().is_none());
        decoder.previous(first.pts + 0.1).unwrap();
        assert!(decoder.video().unwrap().unwrap().gpu.is_some());
        // Cached decoder views must never alias/overwrite retained output frames.
        drop(decoder);
        render(texture);
        verify(&reference);
        // Exercise worker-thread retirement concurrently with UI queue callbacks.
        let video = crate::media::Video::start(&media, 0.0, true).unwrap();
        for _ in 0..140 {
            let frame = match video.frames.recv_timeout(std::time::Duration::from_secs(5)) {
                Ok(frame) => frame.unwrap(),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(e) => panic!("GPU worker stalled: {e}"),
            };
            render(
                frame
                    .gpu
                    .as_ref()
                    .unwrap()
                    .texture(&device, &queue, media.width as u32, media.height as u32)
                    .unwrap(),
            );
        }
        drop(video);
        device.poll(wgpu::Maintain::Wait);
    }
}
