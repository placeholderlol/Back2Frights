use std::{fs::File, io::BufWriter, path::Path, sync::Arc, time::Instant};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

use crate::{
    ViewerError,
    scene::{GpuVertex, SceneData, SceneTexture},
};

pub const DEFAULT_WIDTH: u32 = 1024;
pub const DEFAULT_HEIGHT: u32 = 768;
pub const DEFAULT_YAW_DEG: f32 = 35.0;
pub const DEFAULT_PITCH_DEG: f32 = 15.0;

const FOV_DEG: f32 = 40.0;
const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.04,
    g: 0.05,
    b: 0.08,
    a: 1.0,
};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniforms {
    view_proj: [[f32; 4]; 4],
    camera_pos: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MaterialUniforms {
    diffuse_color: [f32; 4],
}

struct Camera {
    center: Vec3,
    radius: f32,
    yaw_deg: f32,
    pitch_deg: f32,
    zoom: f32,
    initial_yaw_deg: f32,
    initial_pitch_deg: f32,
    turntable: bool,
}

impl Camera {
    fn new(scene: &SceneData, yaw_deg: f32, pitch_deg: f32) -> Self {
        Self {
            center: Vec3::from_array(scene.center),
            radius: scene.radius.max(1e-3),
            yaw_deg,
            pitch_deg: pitch_deg.clamp(-89.0, 89.0),
            zoom: 1.0,
            initial_yaw_deg: yaw_deg,
            initial_pitch_deg: pitch_deg.clamp(-89.0, 89.0),
            turntable: false,
        }
    }

    fn reset(&mut self) {
        self.yaw_deg = self.initial_yaw_deg;
        self.pitch_deg = self.initial_pitch_deg;
        self.zoom = 1.0;
    }

    fn eye_and_distance(&self) -> (Vec3, f32) {
        let half_fov = (FOV_DEG * 0.5).to_radians();
        let base_distance = (self.radius / half_fov.sin()) * 1.15;
        let distance = base_distance * self.zoom;
        let yaw = self.yaw_deg.to_radians();
        let pitch = self.pitch_deg.to_radians();
        let offset = Vec3::new(
            pitch.cos() * yaw.sin(),
            pitch.sin(),
            pitch.cos() * yaw.cos(),
        ) * distance;
        (self.center + offset, distance)
    }

    fn uniforms(&self, width: u32, height: u32) -> FrameUniforms {
        let (eye, distance) = self.eye_and_distance();
        let aspect = (width.max(1) as f32) / (height.max(1) as f32);
        let near = (distance - self.radius * 2.0)
            .max(self.radius * 0.01)
            .max(0.001);
        let far = distance + self.radius * 4.0 + 10.0;
        // D3D9 assets use a left-handed coordinate system (+Y up, +Z forward).
        let view = Mat4::look_at_lh(eye, self.center, Vec3::Y);
        let proj = Mat4::perspective_lh(FOV_DEG.to_radians(), aspect, near, far);
        let view_proj = proj * view;
        FrameUniforms {
            view_proj: view_proj.to_cols_array_2d(),
            camera_pos: [eye.x, eye.y, eye.z, 1.0],
        }
    }
}

struct GpuBatch {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    material_bind_group: wgpu::BindGroup,
}

struct GpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    frame_uniform_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    batches: Vec<GpuBatch>,
}

impl GpuRenderer {
    fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        scene: &SceneData,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewer-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let frame_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("frame-bind-group-layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });

        let material_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("material-bind-group-layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewer-pipeline-layout"),
            bind_group_layouts: &[&frame_bind_group_layout, &material_bind_group_layout],
            push_constant_ranges: &[],
        });

        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x3,
                },
                wgpu::VertexAttribute {
                    offset: 12,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x3,
                },
                wgpu::VertexAttribute {
                    offset: 24,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 32,
                    shader_location: 3,
                    format: wgpu::VertexFormat::Float32x4,
                },
            ],
        };

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("viewer-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[vertex_layout],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let initial_uniforms = FrameUniforms {
            view_proj: Mat4::IDENTITY.to_cols_array_2d(),
            camera_pos: [0.0, 0.0, 1.0, 1.0],
        };
        let frame_uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("frame-uniform-buffer"),
            contents: bytemuck::bytes_of(&initial_uniforms),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let frame_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame-bind-group"),
            layout: &frame_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_uniform_buffer.as_entire_binding(),
            }],
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("diffuse-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let fallback_view = upload_texture(
            &device,
            &queue,
            &SceneTexture {
                name: "<white-fallback>".to_owned(),
                width: 1,
                height: 1,
                mips: vec![vec![255, 255, 255, 255]],
            },
        );

        let texture_views: Vec<wgpu::TextureView> = scene
            .textures
            .iter()
            .map(|tex| upload_texture(&device, &queue, tex))
            .collect();

        let batches = scene
            .batches
            .iter()
            .enumerate()
            .map(|(idx, batch)| {
                let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(&format!("batch-vb-{idx}")),
                    contents: bytemuck::cast_slice(&batch.vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(&format!("batch-ib-{idx}")),
                    contents: bytemuck::cast_slice(&batch.indices),
                    usage: wgpu::BufferUsages::INDEX,
                });
                let material_uniform = MaterialUniforms {
                    diffuse_color: batch.diffuse_color,
                };
                let material_buffer =
                    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(&format!("batch-mat-{idx}")),
                        contents: bytemuck::bytes_of(&material_uniform),
                        usage: wgpu::BufferUsages::UNIFORM,
                    });
                let tex_view = batch
                    .texture_index
                    .and_then(|ti| texture_views.get(ti))
                    .unwrap_or(&fallback_view);
                let material_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(&format!("batch-bg-{idx}")),
                    layout: &material_bind_group_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: material_buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(tex_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                    ],
                });

                GpuBatch {
                    vertex_buffer,
                    index_buffer,
                    index_count: batch.indices.len() as u32,
                    material_bind_group,
                }
            })
            .collect();

        Self {
            device,
            queue,
            pipeline,
            frame_uniform_buffer,
            frame_bind_group,
            batches,
        }
    }

    fn encode_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        uniforms: &FrameUniforms,
    ) {
        self.queue
            .write_buffer(&self.frame_uniform_buffer, 0, bytemuck::bytes_of(uniforms));

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("viewer-render-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(CLEAR_COLOR),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });

        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.frame_bind_group, &[]);
        for batch in &self.batches {
            pass.set_bind_group(1, &batch.material_bind_group, &[]);
            pass.set_vertex_buffer(0, batch.vertex_buffer.slice(..));
            pass.set_index_buffer(batch.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..batch.index_count, 0, 0..1);
        }
    }
}

/// Render `scene` into an offscreen `Rgba8UnormSrgb` buffer and return tightly packed RGBA8 pixels.
pub fn render_offscreen(
    scene: &SceneData,
    width: u32,
    height: u32,
    yaw_deg: f32,
    pitch_deg: f32,
) -> Result<Vec<u8>, ViewerError> {
    if width == 0 || height == 0 {
        return Err(ViewerError::InvalidDimensions { width, height });
    }

    let (_instance, adapter) = create_instance_and_adapter(None)?;
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("back2frights-viewer-offscreen"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::default(),
        },
        None,
    ))?;

    let color_format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let renderer = GpuRenderer::new(device, queue, scene, color_format);

    let color_tex = renderer.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen-color"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: color_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_view = create_depth_view(&renderer.device, width, height);

    let camera = Camera::new(scene, yaw_deg, pitch_deg);
    let uniforms = camera.uniforms(width, height);

    let unpadded_bytes_per_row = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
    let readback_size = u64::from(padded_bytes_per_row) * u64::from(height);

    let readback_buffer = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("offscreen-readback"),
        size: readback_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = renderer
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("offscreen-encoder"),
        });
    renderer.encode_pass(&mut encoder, &color_view, &depth_view, &uniforms);
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &color_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback_buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bytes_per_row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    renderer.queue.submit(Some(encoder.finish()));

    let slice = readback_buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    renderer.device.poll(wgpu::Maintain::Wait);
    rx.recv()
        .map_err(|_| ViewerError::ReadbackChannelClosed)??;

    let mapped = slice.get_mapped_range();
    let mut pixels = Vec::with_capacity((unpadded_bytes_per_row * height) as usize);
    for row in 0..height as usize {
        let start = row * padded_bytes_per_row as usize;
        let end = start + unpadded_bytes_per_row as usize;
        pixels.extend_from_slice(&mapped[start..end]);
    }
    drop(mapped);
    readback_buffer.unmap();

    Ok(pixels)
}

/// Write tightly packed RGBA8 pixel data to a PNG file.
pub fn write_png(
    path: impl AsRef<Path>,
    width: u32,
    height: u32,
    rgba_bytes: &[u8],
) -> Result<(), ViewerError> {
    let expected = (width as usize) * (height as usize) * 4;
    if rgba_bytes.len() != expected {
        return Err(ViewerError::PixelBufferSize {
            width,
            height,
            expected,
            actual: rgba_bytes.len(),
        });
    }
    let file = File::create(path)?;
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header()?;
    png_writer.write_image_data(rgba_bytes)?;
    Ok(())
}

/// Open an interactive native window to inspect `scene`.
pub fn run_window(
    scene: SceneData,
    width: u32,
    height: u32,
    yaw_deg: f32,
    pitch_deg: f32,
    max_frames: Option<u32>,
) -> Result<(), ViewerError> {
    if width == 0 || height == 0 {
        return Err(ViewerError::InvalidDimensions { width, height });
    }

    let event_loop = EventLoop::new()?;
    let mut app = ViewerApp::new(scene, width, height, yaw_deg, pitch_deg, max_frames);
    event_loop.run_app(&mut app)?;
    if let Some(err) = app.fatal_error {
        return Err(err);
    }
    Ok(())
}

struct WindowState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    depth_view: wgpu::TextureView,
    renderer: GpuRenderer,
}

struct ViewerApp {
    scene: SceneData,
    width: u32,
    height: u32,
    camera: Camera,
    max_frames: Option<u32>,
    rendered_frames: u32,
    dragging: bool,
    last_cursor: Option<(f64, f64)>,
    last_tick: Instant,
    state: Option<WindowState>,
    fatal_error: Option<ViewerError>,
}

impl ViewerApp {
    fn new(
        scene: SceneData,
        width: u32,
        height: u32,
        yaw_deg: f32,
        pitch_deg: f32,
        max_frames: Option<u32>,
    ) -> Self {
        let camera = Camera::new(&scene, yaw_deg, pitch_deg);
        Self {
            scene,
            width,
            height,
            camera,
            max_frames,
            rendered_frames: 0,
            dragging: false,
            last_cursor: None,
            last_tick: Instant::now(),
            state: None,
            fatal_error: None,
        }
    }

    fn init_window(&mut self, event_loop: &ActiveEventLoop) -> Result<(), ViewerError> {
        let attrs = Window::default_attributes()
            .with_title(format!("Back2Frights Viewer — {}", self.scene.model_name))
            .with_inner_size(PhysicalSize::new(self.width, self.height));
        let window = Arc::new(event_loop.create_window(attrs)?);

        let (_instance, surface, adapter) = create_surface_and_adapter(window.clone())?;

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("back2frights-viewer-window"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        ))?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .unwrap_or(caps.formats[0]);

        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let depth_view = create_depth_view(&device, config.width, config.height);
        let renderer = GpuRenderer::new(device, queue, &self.scene, config.format);

        window.request_redraw();
        self.state = Some(WindowState {
            window,
            surface,
            config,
            depth_view,
            renderer,
        });
        Ok(())
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        if let Some(state) = &mut self.state {
            let width = size.width.max(1);
            let height = size.height.max(1);
            state.config.width = width;
            state.config.height = height;
            state
                .surface
                .configure(&state.renderer.device, &state.config);
            state.depth_view = create_depth_view(&state.renderer.device, width, height);
            state.window.request_redraw();
        }
    }

    fn render_frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        if self.camera.turntable {
            self.camera.yaw_deg = (self.camera.yaw_deg + dt * 45.0) % 360.0;
        }

        let Some(state) = &mut self.state else {
            return;
        };

        let output = match state.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                state
                    .surface
                    .configure(&state.renderer.device, &state.config);
                state.window.request_redraw();
                return;
            }
            Err(wgpu::SurfaceError::Timeout) => {
                state.window.request_redraw();
                return;
            }
            Err(wgpu::SurfaceError::OutOfMemory | wgpu::SurfaceError::Other) => {
                event_loop.exit();
                return;
            }
        };

        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let uniforms = self
            .camera
            .uniforms(state.config.width, state.config.height);

        let mut encoder =
            state
                .renderer
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("window-encoder"),
                });
        state
            .renderer
            .encode_pass(&mut encoder, &view, &state.depth_view, &uniforms);
        state.renderer.queue.submit(Some(encoder.finish()));
        output.present();

        self.rendered_frames = self.rendered_frames.saturating_add(1);
        if let Some(limit) = self.max_frames
            && self.rendered_frames >= limit
        {
            event_loop.exit();
            return;
        }
        if self.camera.turntable || self.max_frames.is_some() {
            state.window.request_redraw();
        }
    }
}

impl ApplicationHandler for ViewerApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_none()
            && let Err(err) = self.init_window(event_loop)
        {
            self.fatal_error = Some(err);
            event_loop.exit();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => self.resize(size),
            WindowEvent::RedrawRequested => self.render_frame(event_loop),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.dragging = state == ElementState::Pressed;
                if !self.dragging {
                    self.last_cursor = None;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if self.dragging {
                    if let Some((prev_x, prev_y)) = self.last_cursor {
                        let dx = (position.x - prev_x) as f32;
                        let dy = (position.y - prev_y) as f32;
                        // In left-handed view space (+X is screen left at yaw=0),
                        // increasing yaw orbits the camera left so dragging right spins the model right.
                        self.camera.yaw_deg += dx * 0.4;
                        self.camera.pitch_deg =
                            (self.camera.pitch_deg + dy * 0.4).clamp(-89.0, 89.0);
                        if let Some(state) = &self.state {
                            state.window.request_redraw();
                        }
                    }
                    self.last_cursor = Some((position.x, position.y));
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => (pos.y as f32) / 40.0,
                };
                self.camera.zoom = (self.camera.zoom * (1.0 - scroll * 0.1)).clamp(0.15, 8.0);
                if let Some(state) = &self.state {
                    state.window.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Escape) => event_loop.exit(),
                    PhysicalKey::Code(KeyCode::KeyR) => {
                        self.camera.reset();
                        if let Some(state) = &self.state {
                            state.window.request_redraw();
                        }
                    }
                    PhysicalKey::Code(KeyCode::Space) => {
                        self.camera.turntable = !self.camera.turntable;
                        self.last_tick = Instant::now();
                        if let Some(state) = &self.state {
                            state.window.request_redraw();
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn create_surface_and_adapter(
    window: Arc<Window>,
) -> Result<(wgpu::Instance, wgpu::Surface<'static>, wgpu::Adapter), ViewerError> {
    let vulkan_instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    if let Ok(surface) = vulkan_instance.create_surface(window.clone())
        && let Some(adapter) = request_adapter(&vulkan_instance, Some(&surface))
    {
        return Ok((vulkan_instance, surface, adapter));
    }

    let primary_instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..Default::default()
    });
    let surface = primary_instance.create_surface(window)?;
    let adapter =
        request_adapter(&primary_instance, Some(&surface)).ok_or(ViewerError::NoAdapter)?;
    Ok((primary_instance, surface, adapter))
}

fn create_instance_and_adapter(
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<(wgpu::Instance, wgpu::Adapter), ViewerError> {
    let vulkan_instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    if let Some(adapter) = request_adapter(&vulkan_instance, surface) {
        return Ok((vulkan_instance, adapter));
    }

    let primary_instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..Default::default()
    });
    let adapter = request_adapter(&primary_instance, surface).ok_or(ViewerError::NoAdapter)?;
    Ok((primary_instance, adapter))
}

fn request_adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Option<wgpu::Adapter> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: surface,
        force_fallback_adapter: false,
    }))?;
    log_adapter(&adapter);
    Some(adapter)
}

fn log_adapter(adapter: &wgpu::Adapter) {
    let info = adapter.get_info();
    eprintln!(
        "GPU adapter: {} ({:?}, {:?})",
        info.name, info.device_type, info.backend
    );
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewer-depth"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &SceneTexture,
) -> wgpu::TextureView {
    let mip_level_count = (tex.mips.len() as u32).max(1);
    let gpu_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(&tex.name),
        size: wgpu::Extent3d {
            width: tex.width,
            height: tex.height,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    for (level, rgba) in tex.mips.iter().enumerate() {
        let mip_w = (tex.width >> level).max(1);
        let mip_h = (tex.height >> level).max(1);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &gpu_tex,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(mip_w * 4),
                rows_per_image: Some(mip_h),
            },
            wgpu::Extent3d {
                width: mip_w,
                height: mip_h,
                depth_or_array_layers: 1,
            },
        );
    }

    gpu_tex.create_view(&wgpu::TextureViewDescriptor::default())
}
