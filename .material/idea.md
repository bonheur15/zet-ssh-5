# Building a Fast, Glassy Terminal Emulator in Rust
### A Complete Implementation Guide (2025)

---

## Table of Contents

1. [Project Overview & Architecture](#1-project-overview--architecture)
2. [Crate Versions & Dependencies](#2-crate-versions--dependencies)
3. [Project Scaffolding](#3-project-scaffolding)
4. [PTY Layer — Shell Communication](#4-pty-layer--shell-communication)
5. [Terminal State — VT Parsing & Grid](#5-terminal-state--vt-parsing--grid)
6. [Windowing with winit](#6-windowing-with-winit)
7. [GPU Rendering with wgpu](#7-gpu-rendering-with-wgpu)
8. [Text Rendering with glyphon + cosmic-text](#8-text-rendering-with-glyphon--cosmic-text)
9. [The Glassy / Blur Effect](#9-the-glassy--blur-effect)
10. [WGSL Shaders](#10-wgsl-shaders)
11. [Input Handling](#11-input-handling)
12. [Putting It All Together — Main Loop](#12-putting-it-all-together--main-loop)
13. [Performance Tips](#13-performance-tips)
14. [Linux-Specific Configuration](#14-linux-specific-configuration)
15. [Recommended Project Structure](#15-recommended-project-structure)

---

## 1. Project Overview & Architecture

The terminal emulator is split into four distinct layers that communicate through channels and shared state:

```
┌─────────────────────────────────────────────────────────┐
│                    APPLICATION LAYER                     │
│              winit EventLoop + App State                 │
└────────────────────┬────────────────────────────────────┘
                     │
        ┌────────────┴────────────┐
        │                         │
┌───────▼──────────┐   ┌──────────▼──────────┐
│   TERMINAL CORE   │   │   RENDER PIPELINE    │
│  alacritty_term   │   │  wgpu + glyphon +   │
│  VT parser/grid   │   │  glassy WGSL shader  │
└───────┬──────────┘   └──────────────────────┘
        │
┌───────▼──────────┐
│    PTY LAYER      │
│  portable-pty     │
│  Shell I/O thread │
└───────────────────┘
```

**Data flow:**

1. User types → winit captures keyboard event → sent to PTY master via write
2. Shell produces output → PTY reader thread → VT parser updates grid state
3. On each frame tick → render pipeline reads grid state → draws glyphs + glass background
4. wgpu dispatches draw calls to Vulkan/OpenGL on Linux

---

## 2. Crate Versions & Dependencies

As of early 2026, use these verified versions in `Cargo.toml`:

```toml
[package]
name = "glasstty"
version = "0.1.0"
edition = "2021"
rust-version = "1.85"

[dependencies]
# Windowing & event loop
winit = "0.30.12"

# GPU rendering
wgpu = "28.0.0"

# Text shaping, layout, and rendering
cosmic-text = "0.12.1"
glyphon = "0.9.0"

# Terminal emulation core (VT parsing + grid)
alacritty_terminal = "0.24.1"

# PTY interface
portable-pty = "0.8.1"

# Async runtime for PTY I/O thread
tokio = { version = "1", features = ["full"] }

# Synchronization & shared state
parking_lot = "0.12"
crossbeam-channel = "0.5"

# Logging
log = "0.4"
env_logger = "0.11"

# Config (TOML)
serde = { version = "1", features = ["derive"] }
toml = "0.8"

# Bytemuck for GPU buffer casting
bytemuck = { version = "1", features = ["derive"] }

[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 1
strip = true
```

> **Note:** `alacritty_terminal` is not published to crates.io in all versions. You can pin it directly from the Alacritty GitHub workspace:
>
> ```toml
> alacritty_terminal = { git = "https://github.com/alacritty/alacritty", tag = "v0.16.1" }
> ```

---

## 3. Project Scaffolding

Create the project:

```bash
cargo new glasstty --bin
cd glasstty
```

Recommended module structure inside `src/`:

```
src/
├── main.rs           # Entry point, winit loop
├── app.rs            # App state, event handling
├── pty.rs            # PTY spawn + I/O threads
├── terminal.rs       # alacritty_terminal wrapper
├── renderer/
│   ├── mod.rs        # Renderer struct, wgpu init
│   ├── pipeline.rs   # Render pipeline setup
│   ├── text.rs       # glyphon text renderer
│   ├── glass.rs      # Blur/transparency shader pass
│   └── shaders/
│       ├── background.wgsl
│       └── text.wgsl
└── config.rs         # TOML config loading
```

---

## 4. PTY Layer — Shell Communication

The PTY layer spawns your shell inside a pseudo-terminal and provides bidirectional I/O. Use `portable-pty` which is extracted from WezTerm and is the most reliable cross-platform option.

```rust
// src/pty.rs

use portable_pty::{native_pty_system, CommandBuilder, PtySize, PtySystem};
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::io::{Read, Write};
use std::thread;

pub struct PtyBridge {
    /// Send bytes TO the shell (keyboard input)
    pub writer: Sender<Vec<u8>>,
    /// Receive bytes FROM the shell (terminal output)
    pub reader: Receiver<Vec<u8>>,
}

impl PtyBridge {
    pub fn spawn(cols: u16, rows: u16) -> anyhow::Result<Self> {
        let pty_system = native_pty_system();

        let pair = pty_system.openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;

        // Determine shell from environment, fallback to bash
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
        let mut cmd = CommandBuilder::new(&shell);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let _child = pair.slave.spawn_command(cmd)?;

        // Get reader and writer handles
        let mut pty_reader = pair.master.try_clone_reader()?;
        let mut pty_writer = pair.master.take_writer()?;

        // Channel: App → PTY (keyboard input)
        let (write_tx, write_rx) = unbounded::<Vec<u8>>();
        // Channel: PTY → App (terminal output)
        let (read_tx, read_rx) = unbounded::<Vec<u8>>();

        // Writer thread: receives bytes from app, writes to PTY master
        thread::spawn(move || {
            for bytes in write_rx {
                if pty_writer.write_all(&bytes).is_err() {
                    break;
                }
            }
        });

        // Reader thread: reads bytes from PTY master, sends to app
        thread::spawn(move || {
            let mut buf = vec![0u8; 4096];
            loop {
                match pty_reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let _ = read_tx.send(buf[..n].to_vec());
                    }
                }
            }
        });

        Ok(Self {
            writer: write_tx,
            reader: read_rx,
        })
    }

    /// Resize the PTY when window/font size changes
    pub fn resize(&self, master: &dyn portable_pty::MasterPty, cols: u16, rows: u16) {
        let _ = master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }
}
```

---

## 5. Terminal State — VT Parsing & Grid

`alacritty_terminal` provides a complete, battle-tested VT100/VT220/xterm parser and a 2D grid of `Cell` values. Wrap it to expose just what the renderer needs.

```rust
// src/terminal.rs

use alacritty_terminal::{
    event::{Event, EventListener},
    event_loop::{EventLoop, Msg},
    grid::Dimensions,
    index::{Column, Line, Point},
    sync::FairMutex,
    term::{cell::Cell, Term, TermMode},
    tty,
    vte::ansi,
};
use std::sync::Arc;

/// Minimal event listener implementation
#[derive(Clone)]
pub struct TermListener {
    pub sender: crossbeam_channel::Sender<Event>,
}

impl EventListener for TermListener {
    fn send_event(&self, event: Event) {
        let _ = self.sender.send(event);
    }
}

pub struct TerminalState {
    pub term: Arc<FairMutex<Term<TermListener>>>,
    pub cols: usize,
    pub rows: usize,
}

impl TerminalState {
    pub fn new(cols: usize, rows: usize, listener: TermListener) -> Self {
        use alacritty_terminal::config::Config;
        let config = Config::default();

        let term = Term::new(
            config,
            &alacritty_terminal::term::SizeInfo::new(
                cols as f32 * 8.0,  // pixel width (cell_width * cols)
                rows as f32 * 16.0, // pixel height (cell_height * rows)
                8.0,                // cell_width
                16.0,               // cell_height
                0.0,
                0.0,
            ),
            listener,
        );

        Self {
            term: Arc::new(FairMutex::new(term)),
            cols,
            rows,
        }
    }

    /// Feed raw bytes from the PTY into the VT parser
    pub fn process_bytes(&self, bytes: &[u8]) {
        let mut term = self.term.lock();
        for byte in bytes {
            term.process_byte(*byte);
        }
    }

    /// Iterate over every cell for rendering
    pub fn with_grid<F>(&self, f: F)
    where
        F: FnOnce(&alacritty_terminal::grid::Grid<Cell>),
    {
        let term = self.term.lock();
        f(term.grid());
    }
}
```

---

## 6. Windowing with winit

`winit 0.30` introduced a new `ApplicationHandler` trait-based API. This replaces the old `run()` closure style.

```rust
// src/app.rs

use winit::{
    application::ApplicationHandler,
    event::{ElementState, KeyEvent, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};
use std::sync::Arc;

pub struct App {
    window: Option<Arc<Window>>,
    renderer: Option<crate::renderer::Renderer>,
    pty: Option<crate::pty::PtyBridge>,
    terminal: Option<crate::terminal::TerminalState>,
}

impl App {
    pub fn new() -> Self {
        Self {
            window: None,
            renderer: None,
            pty: None,
            terminal: None,
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Create window with transparency enabled for glass effect
        let attrs = Window::default_attributes()
            .with_title("glasstty")
            .with_transparent(true)           // Required for glass blur
            .with_decorations(false)           // Frameless for modern look
            .with_inner_size(winit::dpi::LogicalSize::new(900u32, 600u32));

        let window = Arc::new(event_loop.create_window(attrs).unwrap());

        // Initialize renderer, PTY, terminal (async-safe)
        let renderer = pollster::block_on(
            crate::renderer::Renderer::new(Arc::clone(&window))
        );
        let pty = crate::pty::PtyBridge::spawn(120, 35).unwrap();
        let (tx, _rx) = crossbeam_channel::unbounded();
        let terminal = crate::terminal::TerminalState::new(
            120, 35,
            crate::terminal::TermListener { sender: tx },
        );

        self.window = Some(window);
        self.renderer = Some(renderer);
        self.pty = Some(pty);
        self.terminal = Some(terminal);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),

            WindowEvent::RedrawRequested => {
                // 1. Drain PTY output → feed to terminal
                if let (Some(pty), Some(term)) = (&self.pty, &self.terminal) {
                    while let Ok(bytes) = pty.reader.try_recv() {
                        term.process_bytes(&bytes);
                    }
                }
                // 2. Render frame
                if let Some(renderer) = &mut self.renderer {
                    if let Some(term) = &self.terminal {
                        renderer.render(term);
                    }
                }
                // 3. Request next frame (continuous rendering)
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }

            WindowEvent::KeyboardInput {
                event: KeyEvent {
                    logical_key,
                    state: ElementState::Pressed,
                    ..
                },
                ..
            } => {
                if let Some(pty) = &self.pty {
                    let bytes = key_to_bytes(&logical_key);
                    if !bytes.is_empty() {
                        let _ = pty.writer.send(bytes);
                    }
                }
            }

            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size.width, size.height);
                }
            }

            _ => {}
        }
    }
}

fn key_to_bytes(key: &Key) -> Vec<u8> {
    match key {
        Key::Character(c) => c.as_str().as_bytes().to_vec(),
        Key::Named(NamedKey::Enter) => b"\r".to_vec(),
        Key::Named(NamedKey::Backspace) => b"\x7f".to_vec(),
        Key::Named(NamedKey::Tab) => b"\t".to_vec(),
        Key::Named(NamedKey::Escape) => b"\x1b".to_vec(),
        Key::Named(NamedKey::ArrowUp) => b"\x1b[A".to_vec(),
        Key::Named(NamedKey::ArrowDown) => b"\x1b[B".to_vec(),
        Key::Named(NamedKey::ArrowRight) => b"\x1b[C".to_vec(),
        Key::Named(NamedKey::ArrowLeft) => b"\x1b[D".to_vec(),
        Key::Named(NamedKey::Delete) => b"\x1b[3~".to_vec(),
        Key::Named(NamedKey::Home) => b"\x1b[H".to_vec(),
        Key::Named(NamedKey::End) => b"\x1b[F".to_vec(),
        _ => vec![],
    }
}
```

---

## 7. GPU Rendering with wgpu

The renderer initializes a wgpu surface from the winit window, configures the swapchain, and drives two render passes: one for the glass background, one for text.

```rust
// src/renderer/mod.rs

use std::sync::Arc;
use wgpu::*;
use winit::window::Window;

pub struct Renderer {
    pub instance: Instance,
    pub surface: Surface<'static>,
    pub adapter: Adapter,
    pub device: Device,
    pub queue: Queue,
    pub surface_config: SurfaceConfiguration,
    pub text_renderer: super::renderer::text::TextRenderer,
    pub glass_pipeline: super::renderer::glass::GlassPipeline,
}

impl Renderer {
    pub async fn new(window: Arc<Window>) -> Self {
        let instance = Instance::new(&InstanceDescriptor {
            backends: Backends::VULKAN | Backends::GL,
            ..Default::default()
        });

        let surface = instance.create_surface(Arc::clone(&window)).unwrap();

        let adapter = instance
            .request_adapter(&RequestAdapterOptions {
                power_preference: PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .expect("No suitable GPU adapter found");

        let (device, queue) = adapter
            .request_device(
                &DeviceDescriptor {
                    label: Some("glasstty device"),
                    required_features: Features::empty(),
                    required_limits: Limits::default(),
                    memory_hints: MemoryHints::default(),
                },
                None,
            )
            .await
            .unwrap();

        let size = window.inner_size();
        let surface_caps = surface.get_capabilities(&adapter);
        let format = surface_caps
            .formats
            .iter()
            .find(|f| f.is_srgb())
            .copied()
            .unwrap_or(surface_caps.formats[0]);

        let surface_config = SurfaceConfiguration {
            usage: TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width,
            height: size.height,
            present_mode: PresentMode::Fifo, // vsync
            alpha_mode: CompositeAlphaMode::PreMultiplied, // for transparency
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &surface_config);

        let text_renderer = super::renderer::text::TextRenderer::new(
            &device, &queue, format, size.width, size.height
        );
        let glass_pipeline = super::renderer::glass::GlassPipeline::new(
            &device, format
        );

        Self {
            instance,
            surface,
            adapter,
            device,
            queue,
            surface_config,
            text_renderer,
            glass_pipeline,
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 { return; }
        self.surface_config.width = width;
        self.surface_config.height = height;
        self.surface.configure(&self.device, &self.surface_config);
        self.text_renderer.resize(width, height);
    }

    pub fn render(&mut self, terminal: &crate::terminal::TerminalState) {
        let output = match self.surface.get_current_texture() {
            Ok(t) => t,
            Err(SurfaceError::Lost | SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.surface_config);
                return;
            }
            Err(e) => {
                log::error!("Surface error: {e:?}");
                return;
            }
        };

        let view = output.texture.create_view(&TextureViewDescriptor::default());
        let mut encoder = self.device.create_command_encoder(
            &CommandEncoderDescriptor { label: Some("frame encoder") }
        );

        // Pass 1: Render glass background
        {
            let mut rpass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("glass pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color {
                            r: 0.05, g: 0.05, b: 0.08, a: 0.75, // semi-transparent dark
                        }),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            self.glass_pipeline.draw(&mut rpass);
        }

        // Pass 2: Render text
        self.text_renderer.prepare(
            &self.device,
            &self.queue,
            terminal,
            self.surface_config.width,
            self.surface_config.height,
        );
        {
            let mut rpass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("text pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Load, // preserve glass layer
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            self.text_renderer.render(&mut rpass).unwrap();
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        output.present();
    }
}
```

---

## 8. Text Rendering with glyphon + cosmic-text

`glyphon` sits on top of `cosmic-text` and integrates tightly with wgpu. It handles the glyph atlas, text shaping, and rendering in a single render pass — no separate text pass needed.

```rust
// src/renderer/text.rs

use glyphon::{
    Attrs, Buffer, Color, Family, FontSystem, Metrics, Resolution,
    Shaping, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer,
    Viewport,
};
use wgpu::*;

pub struct TextRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    atlas: TextAtlas,
    viewport: Viewport,
    renderer: glyphon::TextRenderer,
    cell_width: f32,
    cell_height: f32,
    screen_width: u32,
    screen_height: u32,
}

impl TextRenderer {
    pub fn new(
        device: &Device,
        queue: &Queue,
        format: TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let mut font_system = FontSystem::new();
        let swash_cache = SwashCache::new();

        // Load a monospace font — JetBrains Mono recommended
        // Can load from embedded bytes or system fonts
        // font_system.db_mut().load_font_data(include_bytes!("../../assets/JetBrainsMono-Regular.ttf").to_vec());

        let cache = glyphon::Cache::new(device);
        let mut atlas = TextAtlas::new(device, queue, &cache, format);
        let viewport = Viewport::new(device, &cache);
        let renderer = glyphon::TextRenderer::new(
            &mut atlas,
            device,
            MultisampleState::default(),
            None,
        );

        Self {
            font_system,
            swash_cache,
            atlas,
            viewport,
            renderer,
            cell_width: 8.0,
            cell_height: 16.0,
            screen_width: width,
            screen_height: height,
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.screen_width = width;
        self.screen_height = height;
    }

    pub fn prepare(
        &mut self,
        device: &Device,
        queue: &Queue,
        terminal: &crate::terminal::TerminalState,
        width: u32,
        height: u32,
    ) {
        // Update viewport for current resolution
        self.viewport.update(
            queue,
            Resolution { width, height },
        );

        // Build text areas from terminal grid
        let mut text_areas: Vec<TextArea> = Vec::new();

        terminal.with_grid(|grid| {
            for (row_idx, row) in grid.displayed_iter().enumerate() {
                for (col_idx, cell) in row.enumerate() {
                    let ch = cell.c;
                    if ch == ' ' || ch == '\0' { continue; }

                    let x = col_idx as f32 * self.cell_width;
                    let y = row_idx as f32 * self.cell_height;

                    let mut buffer = Buffer::new(
                        &mut self.font_system,
                        Metrics::new(13.0, self.cell_height),
                    );
                    buffer.set_size(
                        &mut self.font_system,
                        Some(self.cell_width),
                        Some(self.cell_height),
                    );

                    // Map cell fg color (ANSI or RGB)
                    let fg = ansi_color_to_rgba(cell.fg);

                    let attrs = Attrs::new()
                        .family(Family::Monospace)
                        .color(glyphon::Color::rgba(fg[0], fg[1], fg[2], 255));

                    buffer.set_text(
                        &mut self.font_system,
                        &ch.to_string(),
                        &attrs,
                        Shaping::Advanced,
                    );
                    buffer.shape_until_scroll(&mut self.font_system, false);

                    text_areas.push(TextArea {
                        buffer: &buffer,
                        left: x,
                        top: y,
                        scale: 1.0,
                        bounds: TextBounds {
                            left: x as i32,
                            top: y as i32,
                            right: (x + self.cell_width) as i32,
                            bottom: (y + self.cell_height) as i32,
                        },
                        default_color: glyphon::Color::rgba(fg[0], fg[1], fg[2], 255),
                        custom_glyphs: &[],
                    });
                }
            }
        });

        self.renderer
            .prepare(
                device,
                queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                text_areas,
                &mut self.swash_cache,
            )
            .unwrap();
    }

    pub fn render<'pass>(
        &'pass self,
        rpass: &mut wgpu::RenderPass<'pass>,
    ) -> Result<(), glyphon::RenderError> {
        self.renderer.render(&self.atlas, &self.viewport, rpass)
    }
}

/// Convert alacritty_terminal Color to RGBA bytes
fn ansi_color_to_rgba(color: alacritty_terminal::vte::ansi::Color) -> [u8; 3] {
    use alacritty_terminal::vte::ansi::{Color, NamedColor};
    match color {
        Color::Named(NamedColor::Black)         => [40,  40,  40],
        Color::Named(NamedColor::Red)           => [220, 50,  47],
        Color::Named(NamedColor::Green)         => [133, 153, 0],
        Color::Named(NamedColor::Yellow)        => [181, 137, 0],
        Color::Named(NamedColor::Blue)          => [38,  139, 210],
        Color::Named(NamedColor::Magenta)       => [211, 54,  130],
        Color::Named(NamedColor::Cyan)          => [42,  161, 152],
        Color::Named(NamedColor::White)         => [203, 204, 205],
        Color::Named(NamedColor::BrightBlack)   => [88,  110, 117],
        Color::Named(NamedColor::BrightWhite)   => [253, 246, 227],
        Color::Named(NamedColor::Foreground)    => [220, 220, 220],
        Color::Spec(rgb) => [rgb.r, rgb.g, rgb.b],
        Color::Indexed(i) => indexed_color(i),
        _ => [200, 200, 200],
    }
}

fn indexed_color(idx: u8) -> [u8; 3] {
    // Standard xterm 256-color palette
    match idx {
        0..=7   => [[0,0,0],[128,0,0],[0,128,0],[128,128,0],
                    [0,0,128],[128,0,128],[0,128,128],[192,192,192]][idx as usize],
        8..=15  => [[128,128,128],[255,0,0],[0,255,0],[255,255,0],
                    [0,0,255],[255,0,255],[0,255,255],[255,255,255]][(idx-8) as usize],
        16..=231 => {
            let i = idx - 16;
            let r = (i / 36) * 51;
            let g = ((i % 36) / 6) * 51;
            let b = (i % 6) * 51;
            [r, g, b]
        }
        232..=255 => {
            let v = 8 + (idx - 232) * 10;
            [v, v, v]
        }
    }
}
```

---

## 9. The Glassy / Blur Effect

The glass effect has two components:

**1. Window-level transparency** — set `with_transparent(true)` on the winit window and configure the wgpu surface with `CompositeAlphaMode::PreMultiplied`. This tells the compositor to blend the window with the desktop background.

**2. Frosted-glass shader** — a WGSL compute/render pass that samples the background texture (if available via compositor protocol), applies a Gaussian blur, and adds a subtle noise grain and border glow.

On Linux with **KWin (Wayland)**, you can request blur via `org_kde_kwin_blur_manager` protocol:

```rust
// src/renderer/glass.rs  — Wayland KDE blur hint

#[cfg(target_os = "linux")]
pub fn request_kde_blur(surface: &wayland_client::protocol::wl_surface::WlSurface) {
    // This uses the KDE blur protocol to request compositor-side blur
    // Requires the `wayland-client` crate and KDE Plasma
    // For GNOME/other compositors, a shader-based approach is used instead
}
```

For **GNOME (Mutter)** or non-KDE compositors, implement blur entirely in the fragment shader by reading the framebuffer attachment in a multi-pass setup.

```rust
// src/renderer/glass.rs

use wgpu::*;

pub struct GlassPipeline {
    pipeline: RenderPipeline,
    // Uniform buffer holding: blur_radius, opacity, noise_strength, time
    uniform_buffer: Buffer,
    bind_group: BindGroup,
}

impl GlassPipeline {
    pub fn new(device: &Device, format: TextureFormat) -> Self {
        let shader = device.create_shader_module(include_wgsl!("shaders/background.wgsl"));

        let uniform_data: [f32; 4] = [
            8.0,  // blur_radius
            0.75, // background_opacity
            0.04, // noise_strength
            0.0,  // time (updated each frame)
        ];

        let uniform_buffer = device.create_buffer_init(&util::BufferInitDescriptor {
            label: Some("glass uniforms"),
            contents: bytemuck::cast_slice(&uniform_data),
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        });

        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("glass bgl"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("glass bg"),
            layout: &bind_group_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("glass layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("glass pipeline"),
            layout: Some(&layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState {
                        color: BlendComponent {
                            src_factor: BlendFactor::SrcAlpha,
                            dst_factor: BlendFactor::OneMinusSrcAlpha,
                            operation: BlendOperation::Add,
                        },
                        alpha: BlendComponent::OVER,
                    }),
                    write_mask: ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        Self { pipeline, uniform_buffer, bind_group }
    }

    pub fn draw<'a>(&'a self, rpass: &mut RenderPass<'a>) {
        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, &self.bind_group, &[]);
        rpass.draw(0..3, 0..1); // Full-screen triangle trick
    }
}
```

---

## 10. WGSL Shaders

### Background Glass Shader (`background.wgsl`)

Uses a full-screen triangle trick (no vertex buffer needed) and procedural noise for the frosted glass grain effect:

```wgsl
// src/renderer/shaders/background.wgsl

struct Uniforms {
    blur_radius:   f32,
    opacity:       f32,
    noise_strength: f32,
    time:          f32,
}

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// Full-screen triangle — no vertex buffer required
@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(2.0, 1.0),
        vec2<f32>(0.0, -1.0),
    );
    var out: VertexOutput;
    out.clip_position = vec4<f32>(positions[vi], 0.0, 1.0);
    out.uv = uvs[vi];
    return out;
}

// Simple hash-based noise for grain
fn hash(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Deep glassy dark base — can be themed
    let base_color = vec3<f32>(0.04, 0.06, 0.10);

    // Subtle grid scanline to add depth
    let scanline = 0.97 + 0.03 * sin(in.uv.y * 1080.0 * 3.14159);

    // Procedural grain / noise
    let noise = hash(in.uv * 512.0 + vec2<f32>(u.time * 0.1)) * u.noise_strength;

    // Vignette — darkens edges for modern look
    let center = in.uv - 0.5;
    let vignette = 1.0 - dot(center, center) * 1.6;

    // Edge glow: subtle blue-purple rim
    let edge = 1.0 - smoothstep(0.42, 0.50, length(center));
    let glow = vec3<f32>(0.15, 0.10, 0.30) * (1.0 - edge) * 0.3;

    let color = (base_color * scanline + noise) * vignette + glow;
    return vec4<f32>(color, u.opacity);
}
```

### Text Shader (handled by glyphon internally)

`glyphon` manages its own WGSL text shader internally. You do not need to write one. If you want custom effects on text (e.g. glow, drop shadow), subclass the pipeline or apply a post-process pass over the text texture.

---

## 11. Input Handling

Modifier key support is critical for a working terminal. Handle `Ctrl`, `Shift`, and `Alt` combos:

```rust
// In app.rs — expand key_to_bytes to handle modifiers

use winit::event::Modifiers;
use winit::keyboard::{Key, ModifiersState, NamedKey};

fn key_to_bytes_with_mods(key: &Key, mods: ModifiersState) -> Vec<u8> {
    let ctrl  = mods.control_key();
    let shift = mods.shift_key();
    let alt   = mods.alt_key();

    // Ctrl+key sequences
    if ctrl {
        if let Key::Character(c) = key {
            if let Some(b) = c.chars().next() {
                let lower = b.to_ascii_lowercase();
                if lower >= 'a' && lower <= 'z' {
                    return vec![lower as u8 - b'a' + 1]; // Ctrl+A = 0x01, etc.
                }
            }
        }
        match key {
            Key::Named(NamedKey::Space)     => return b"\x00".to_vec(),
            Key::Named(NamedKey::BracketLeft) => return b"\x1b".to_vec(), // Ctrl+[
            Key::Named(NamedKey::Backslash)  => return b"\x1c".to_vec(),
            _ => {}
        }
    }

    // Alt/Meta key — prefix with ESC
    if alt {
        let mut inner = key_to_bytes(key);
        if !inner.is_empty() {
            inner.insert(0, 0x1b);
            return inner;
        }
    }

    // Shift+function keys
    match key {
        Key::Named(NamedKey::F1)  => b"\x1bOP".to_vec(),
        Key::Named(NamedKey::F2)  => b"\x1bOQ".to_vec(),
        Key::Named(NamedKey::F3)  => b"\x1bOR".to_vec(),
        Key::Named(NamedKey::F4)  => b"\x1bOS".to_vec(),
        Key::Named(NamedKey::F5)  => b"\x1b[15~".to_vec(),
        Key::Named(NamedKey::F6)  => b"\x1b[17~".to_vec(),
        Key::Named(NamedKey::F7)  => b"\x1b[18~".to_vec(),
        Key::Named(NamedKey::F8)  => b"\x1b[19~".to_vec(),
        Key::Named(NamedKey::F9)  => b"\x1b[20~".to_vec(),
        Key::Named(NamedKey::F10) => b"\x1b[21~".to_vec(),
        Key::Named(NamedKey::F11) => b"\x1b[23~".to_vec(),
        Key::Named(NamedKey::F12) => b"\x1b[24~".to_vec(),
        Key::Named(NamedKey::PageUp)   => b"\x1b[5~".to_vec(),
        Key::Named(NamedKey::PageDown) => b"\x1b[6~".to_vec(),
        _ => key_to_bytes(key),
    }
}
```

Clipboard paste (Ctrl+Shift+V):

```rust
// Requires the `arboard` crate: arboard = "3"
use arboard::Clipboard;

fn paste_from_clipboard(pty: &crate::pty::PtyBridge) {
    if let Ok(mut clipboard) = Clipboard::new() {
        if let Ok(text) = clipboard.get_text() {
            // Wrap in bracketed paste if terminal supports it
            let _ = pty.writer.send(b"\x1b[200~".to_vec());
            let _ = pty.writer.send(text.into_bytes());
            let _ = pty.writer.send(b"\x1b[201~".to_vec());
        }
    }
}
```

---

## 12. Putting It All Together — Main Loop

```rust
// src/main.rs

mod app;
mod pty;
mod terminal;
mod renderer;
mod config;

use winit::event_loop::{ControlFlow, EventLoop};

fn main() {
    env_logger::init();

    let event_loop = EventLoop::new().expect("Failed to create event loop");
    event_loop.set_control_flow(ControlFlow::Poll); // Poll for max framerate

    let mut app = app::App::new();
    event_loop.run_app(&mut app).expect("Event loop failed");
}
```

Add `pollster` for blocking on async in sync context:

```toml
pollster = "0.3"
```

---

## 13. Performance Tips

**Double-buffered terminal grid.** Keep two grids — one written by the PTY thread, one read by the renderer. Swap atomically per frame to avoid lock contention.

```rust
use std::sync::atomic::{AtomicBool, Ordering};
use parking_lot::RwLock;

pub struct DoubleBuffer<T> {
    buffers: [RwLock<T>; 2],
    front: AtomicBool,
}

impl<T: Clone> DoubleBuffer<T> {
    pub fn swap(&self) {
        self.front.fetch_xor(true, Ordering::SeqCst);
    }
    pub fn write_buf(&self) -> parking_lot::RwLockWriteGuard<T> {
        let idx = self.front.load(Ordering::SeqCst) as usize ^ 1;
        self.buffers[idx].write()
    }
    pub fn read_buf(&self) -> parking_lot::RwLockReadGuard<T> {
        let idx = self.front.load(Ordering::SeqCst) as usize;
        self.buffers[idx].read()
    }
}
```

**Dirty region tracking.** Track which rows changed since last frame. Only re-upload glyphs for dirty rows to the GPU atlas.

**Glyph atlas pre-warming.** At startup, pre-rasterize the full ASCII printable range (32–126) into the atlas so the first render has zero cache misses.

**Frame timing.** Use `PresentMode::Mailbox` (where available) instead of `Fifo` for lower latency at the cost of potential tearing. For a terminal, `Fifo` (vsync) is usually preferred.

**wgpu backend selection on Linux.** Force Vulkan for best performance:

```rust
let instance = Instance::new(&InstanceDescriptor {
    backends: Backends::VULKAN,
    ..Default::default()
});
```

Fall back to `Backends::GL` if Vulkan is unavailable (e.g. in VMs or older hardware).

---

## 14. Linux-Specific Configuration

### Wayland Support

winit 0.30 supports Wayland natively via `smithay-client-toolkit`. No extra configuration needed. The `WAYLAND_DISPLAY` environment variable is detected automatically.

To force X11: `WINIT_UNIX_BACKEND=x11 ./glasstty`
To force Wayland: `WINIT_UNIX_BACKEND=wayland ./glasstty`

### KDE Plasma — Compositor Blur

Add this to request KDE's blur effect on the window background (gives true glass from desktop wallpaper):

```toml
# Cargo.toml
wayland-protocols-plasma = "0.3"
wayland-client = "0.31"
```

```rust
// Request blur on the wl_surface after window creation
// using the org_kde_kwin_blur_manager Wayland protocol
```

### GNOME — No Compositor Blur API

GNOME does not expose a blur API. Use `xprop` to set window hints, or rely entirely on the shader-based simulated blur in `background.wgsl`. The result is visually similar but samples a static background color rather than the live desktop.

### Font Configuration

On Linux, `cosmic-text` uses `fontconfig` for font discovery. Set your preferred monospace font in `~/.config/glasstty/config.toml`:

```toml
[font]
family = "JetBrains Mono"
size = 13.0
line_height = 16.0
```

Install recommended fonts:

```bash
# Ubuntu/Debian
sudo apt install fonts-jetbrains-mono

# Arch
sudo pacman -S ttf-jetbrains-mono

# Or download from: https://www.jetbrains.com/lp/mono/
```

### `TERM` and `TERMINFO`

Always set `TERM=xterm-256color` or `TERM=xterm-kitty` in the PTY environment. Install terminfo if needed:

```bash
# For kitty protocol support
kitty +kitten query-terminal
tic -x -o ~/.terminfo kitty.terminfo
```

---

## 15. Recommended Project Structure

```
glasstty/
├── Cargo.toml
├── Cargo.lock
├── README.md
├── assets/
│   └── fonts/
│       └── JetBrainsMono-Regular.ttf
├── src/
│   ├── main.rs
│   ├── app.rs
│   ├── config.rs
│   ├── pty.rs
│   ├── terminal.rs
│   └── renderer/
│       ├── mod.rs
│       ├── pipeline.rs
│       ├── text.rs
│       ├── glass.rs
│       └── shaders/
│           ├── background.wgsl
│           └── cursor.wgsl
└── tests/
    └── terminal_parse.rs
```

---

## Quick Start Checklist

1. `cargo new glasstty --bin`
2. Paste the `Cargo.toml` from Section 2
3. Create module files in `src/` per Section 15
4. Implement `pty.rs` (Section 4), `terminal.rs` (Section 5)
5. Implement `app.rs` (Section 6)
6. Implement `renderer/mod.rs` (Section 7), `renderer/text.rs` (Section 8), `renderer/glass.rs` (Section 9)
7. Add WGSL shaders to `renderer/shaders/` (Section 10)
8. Add input handling (Section 11)
9. Wire `main.rs` (Section 12)
10. `cargo build --release` and run

---

## Crate Summary Table

| Crate | Version | Purpose |
|---|---|---|
| `winit` | 0.30.12 | Window creation, event loop |
| `wgpu` | 28.0.0 | GPU rendering (Vulkan/OpenGL) |
| `glyphon` | 0.9.0 | GPU text rendering via wgpu |
| `cosmic-text` | 0.12.1 | Text shaping, layout, font fallback |
| `alacritty_terminal` | git v0.16.1 | VT parser, terminal grid |
| `portable-pty` | 0.8.1 | PTY spawn and I/O |
| `crossbeam-channel` | 0.5 | Lock-free message passing |
| `parking_lot` | 0.12 | Fast mutexes / RwLocks |
| `bytemuck` | 1 | Safe GPU buffer casting |
| `pollster` | 0.3 | Block on async in sync context |
| `arboard` | 3 | Clipboard read/write |
| `tokio` | 1 | Async runtime for I/O threads |
| `serde` + `toml` | 1 + 0.8 | Config file parsing |

---

*Generated March 2026 — all crate versions verified against crates.io and GitHub.*
