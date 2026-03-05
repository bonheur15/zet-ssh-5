use crate::config::FontConfig;
use crate::terminal::RenderSnapshot;
use glyphon::{
    Attrs, Family, FontSystem, Metrics, Resolution, Shaping, SwashCache, TextArea, TextAtlas,
    TextBounds, TextRenderer, Viewport,
};

pub struct TerminalTextRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    atlas: TextAtlas,
    viewport: Viewport,
    renderer: TextRenderer,
    buffer: glyphon::Buffer,
    font_size: f32,
    line_height: f32,
    width: u32,
    height: u32,
    cached_text: String,
    needs_prepare: bool,
}

impl TerminalTextRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        font_cfg: &FontConfig,
    ) -> Self {
        let mut font_system = FontSystem::new();
        let cache = glyphon::Cache::new(device);
        let mut atlas = TextAtlas::new(device, queue, &cache, format);
        let viewport = Viewport::new(device, &cache);
        let renderer =
            TextRenderer::new(&mut atlas, device, wgpu::MultisampleState::default(), None);

        let mut buffer = glyphon::Buffer::new(
            &mut font_system,
            Metrics::new(font_cfg.size, font_cfg.line_height),
        );
        buffer.set_size(&mut font_system, Some(width as f32), Some(height as f32));

        Self {
            font_system,
            swash_cache: SwashCache::new(),
            atlas,
            viewport,
            renderer,
            buffer,
            font_size: font_cfg.size,
            line_height: font_cfg.line_height,
            width,
            height,
            cached_text: String::new(),
            needs_prepare: true,
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.buffer.set_size(
            &mut self.font_system,
            Some(width as f32),
            Some(height as f32),
        );
        self.needs_prepare = true;
    }

    pub fn grid_size(&self) -> (u16, u16) {
        let cols = (self.width as f32 / (self.font_size * 0.60))
            .floor()
            .max(20.0) as u16;
        let rows = (self.height as f32 / self.line_height).floor().max(5.0) as u16;
        (cols, rows)
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        snapshot: &RenderSnapshot,
    ) -> anyhow::Result<()> {
        self.viewport.update(
            queue,
            Resolution {
                width: self.width,
                height: self.height,
            },
        );

        let mut joined = snapshot.lines.join("\n");
        if !joined.is_empty() {
            joined.push('\n');
        }

        let mut cursor_line = " ".repeat(snapshot.cursor_col);
        cursor_line.push('█');
        joined.push_str(&cursor_line);

        if self.needs_prepare || joined != self.cached_text {
            let attrs = Attrs::new().family(Family::Monospace);
            self.buffer
                .set_text(&mut self.font_system, &joined, &attrs, Shaping::Advanced);
            self.buffer.shape_until_scroll(&mut self.font_system, false);

            self.renderer.prepare(
                device,
                queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                [TextArea {
                    buffer: &self.buffer,
                    left: 18.0,
                    top: 18.0,
                    scale: 1.0,
                    bounds: TextBounds {
                        left: 0,
                        top: 0,
                        right: self.width as i32,
                        bottom: self.height as i32,
                    },
                    default_color: glyphon::Color::rgb(224, 228, 238),
                    custom_glyphs: &[],
                }],
                &mut self.swash_cache,
            )?;

            self.cached_text = joined;
            self.needs_prepare = false;
        }

        Ok(())
    }

    pub fn render<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
    ) -> Result<(), glyphon::RenderError> {
        self.renderer.render(&self.atlas, &self.viewport, pass)
    }
}
