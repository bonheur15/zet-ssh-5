pub mod cell_bg;
pub mod glass;
pub mod text;

use crate::config::AppConfig;
use crate::terminal::RenderSnapshot;
use std::sync::Arc;
use text::TerminalTextRenderer;
use winit::window::Window;

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    glass: glass::GlassPipeline,
    cell_bg: cell_bg::CellBackgroundRenderer,
    text: TerminalTextRenderer,
}

impl Renderer {
    pub async fn new(window: Arc<Window>, app_cfg: &AppConfig) -> anyhow::Result<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
            ..Default::default()
        });

        let surface = instance.create_surface(window.clone())?;

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .context("no compatible GPU adapter")?;

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .context("failed to request GPU device")?;

        let surface_caps = surface.get_capabilities(&adapter);
        let format = surface_caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(surface_caps.formats[0]);

        let size = window.inner_size();
        let present_mode = if surface_caps
            .present_modes
            .contains(&wgpu::PresentMode::Mailbox)
        {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::Fifo
        };

        let alpha_mode = if surface_caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else {
            surface_caps.alpha_modes[0]
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };

        surface.configure(&device, &config);

        let glass = glass::GlassPipeline::new(
            &device,
            format,
            app_cfg.render.opacity,
            app_cfg.render.noise,
        );

        let text = TerminalTextRenderer::new(
            &device,
            &queue,
            format,
            config.width,
            config.height,
            &app_cfg.font,
        );
        let cell_bg = cell_bg::CellBackgroundRenderer::new(&device, format);

        Ok(Self {
            surface,
            device,
            queue,
            config,
            glass,
            cell_bg,
            text,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.text.resize(width, height);
    }

    pub fn grid_size(&self) -> (u16, u16) {
        self.text.grid_size()
    }

    pub fn render(&mut self, snapshot: &RenderSnapshot) -> anyhow::Result<()> {
        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(()),
            Err(e) => return Err(anyhow::anyhow!("surface error: {e:?}")),
        };

        let (x_offset, y_offset, cell_width, line_height) = self.text.layout_metrics();
        self.cell_bg.prepare(
            &self.device,
            &self.queue,
            self.config.width,
            self.config.height,
            x_offset,
            y_offset,
            cell_width,
            line_height,
            &snapshot.backgrounds,
        );
        self.text.prepare(&self.device, &self.queue, snapshot)?;

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("zet-ssh pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.015,
                            g: 0.020,
                            b: 0.030,
                            a: 0.01,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });

            self.glass.draw(&mut pass);
            self.cell_bg.draw(&mut pass);
            let _ = self.text.render(&mut pass);
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        frame.present();
        Ok(())
    }
}

use anyhow::Context;
