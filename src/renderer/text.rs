use crate::config::FontConfig;
use crate::terminal::RenderSnapshot;
use glyphon::fontdb::Database;
use glyphon::{
    Attrs, Color, Family, FontSystem, Metrics, Resolution, Shaping, SwashCache, TextArea,
    TextAtlas, TextBounds, TextRenderer, Viewport,
};

pub struct TerminalTextRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    atlas: TextAtlas,
    viewport: Viewport,
    renderer: TextRenderer,
    buffer: glyphon::Buffer,
    line_height: f32,
    cell_width: f32,
    width: u32,
    height: u32,
    x_offset: f32,
    y_offset: f32,
    last_fingerprint: u64,
    needs_prepare: bool,
}

impl TerminalTextRenderer {
    fn has_monospace_family(db: &Database, family: &str) -> bool {
        db.faces().any(|face| {
            face.monospaced
                && face
                    .families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(family))
        })
    }

    fn select_monospace_family(font_system: &mut FontSystem, preferred: &str) -> String {
        let fallback_candidates = [
            preferred,
            "Noto Sans Mono",
            "DejaVu Sans Mono",
            "Liberation Mono",
            "Ubuntu Mono",
        ];

        let selected = fallback_candidates
            .iter()
            .find(|family| Self::has_monospace_family(font_system.db(), family))
            .copied()
            .unwrap_or("Noto Sans Mono");

        font_system.db_mut().set_monospace_family(selected);
        selected.to_string()
    }

    fn estimate_cell_width(font_system: &mut FontSystem, font_size: f32, line_height: f32) -> f32 {
        let mut probe = glyphon::Buffer::new(font_system, Metrics::new(font_size, line_height));
        probe.set_wrap(font_system, glyphon::Wrap::None);
        probe.set_monospace_width(font_system, Some(font_size * 0.60));
        probe.set_text(
            font_system,
            "MMMMMMMMMM",
            &Attrs::new().family(Family::Monospace),
            Shaping::Basic,
        );
        probe.shape_until_scroll(font_system, false);
        if let Some(run) = probe.layout_runs().next() {
            (run.line_w / 10.0).max(4.0)
        } else {
            (font_size * 0.60).max(4.0)
        }
    }

    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        font_cfg: &FontConfig,
    ) -> Self {
        let mut font_system = FontSystem::new();
        let selected_family = Self::select_monospace_family(&mut font_system, &font_cfg.family);
        log::info!("Using terminal monospace family: {}", selected_family);

        let cache = glyphon::Cache::new(device);
        let mut atlas = TextAtlas::new(device, queue, &cache, format);
        let viewport = Viewport::new(device, &cache);
        let renderer =
            TextRenderer::new(&mut atlas, device, wgpu::MultisampleState::default(), None);

        let cell_width =
            Self::estimate_cell_width(&mut font_system, font_cfg.size, font_cfg.line_height);

        let mut buffer = glyphon::Buffer::new(
            &mut font_system,
            Metrics::new(font_cfg.size, font_cfg.line_height),
        );
        buffer.set_wrap(&mut font_system, glyphon::Wrap::None);
        buffer.set_monospace_width(&mut font_system, Some(cell_width));
        buffer.set_tab_width(&mut font_system, 4);
        buffer.set_size(&mut font_system, Some(width as f32), Some(height as f32));

        Self {
            font_system,
            swash_cache: SwashCache::new(),
            atlas,
            viewport,
            renderer,
            buffer,
            line_height: font_cfg.line_height,
            cell_width,
            width,
            height,
            x_offset: 18.0,
            y_offset: 18.0,
            last_fingerprint: 0,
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

    pub fn layout_metrics(&self) -> (f32, f32, f32, f32) {
        (
            self.x_offset,
            self.y_offset,
            self.cell_width,
            self.line_height,
        )
    }

    pub fn grid_size(&self) -> (u16, u16) {
        let content_w = (self.width as f32 - self.x_offset * 2.0).max(self.cell_width);
        let content_h = (self.height as f32 - self.y_offset * 2.0).max(self.line_height);
        let cols = (content_w / self.cell_width).floor().max(20.0) as u16;
        let rows = (content_h / self.line_height).floor().max(5.0) as u16;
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

        if self.needs_prepare || snapshot.fingerprint != self.last_fingerprint {
            let default_attrs = Attrs::new()
                .family(Family::Monospace)
                .color(Color::rgb(224, 228, 238));

            let spans = snapshot.spans.iter().map(|span| {
                let mut attrs = Attrs::new()
                    .family(Family::Monospace)
                    .color(Color::rgb(span.fg[0], span.fg[1], span.fg[2]));
                if span.bold {
                    attrs = attrs.weight(glyphon::Weight::BOLD);
                }
                (span.text.as_str(), attrs)
            });

            self.buffer.set_rich_text(
                &mut self.font_system,
                spans,
                &default_attrs,
                Shaping::Basic,
                None,
            );
            self.buffer.shape_until_scroll(&mut self.font_system, false);

            self.renderer.prepare(
                device,
                queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                [TextArea {
                    buffer: &self.buffer,
                    left: self.x_offset,
                    top: self.y_offset,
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

            self.last_fingerprint = snapshot.fingerprint;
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
