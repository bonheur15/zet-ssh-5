use crate::config::AppConfig;
use crate::pty::{PtyBridge, PtyDimensions};
use crate::renderer::Renderer;
use crate::terminal::TerminalState;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

pub struct App {
    cfg: AppConfig,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    terminal: Option<TerminalState>,
    pty: Option<PtyBridge>,
    modifiers: ModifiersState,
    next_frame_at: Instant,
    frame_interval: Duration,
    needs_redraw: bool,
}

impl App {
    pub fn new(cfg: AppConfig) -> Self {
        let frame_interval = Duration::from_secs_f64(1.0 / cfg.render.fps.max(1) as f64);
        Self {
            cfg,
            window: None,
            renderer: None,
            terminal: None,
            pty: None,
            modifiers: ModifiersState::empty(),
            next_frame_at: Instant::now(),
            frame_interval,
            needs_redraw: true,
        }
    }

    fn send_input(&mut self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        if let Some(pty) = &self.pty {
            let _ = pty.input_tx.send(bytes);
            self.needs_redraw = true;
        }
    }

    fn handle_keyboard(&mut self, key_event: KeyEvent) {
        if key_event.state != ElementState::Pressed {
            return;
        }

        if self.modifiers.control_key() && self.modifiers.shift_key() {
            if matches!(key_event.logical_key, Key::Character(ref s) if s.eq_ignore_ascii_case("v"))
            {
                self.paste_clipboard();
                return;
            }
        }

        let bytes = key_to_bytes(
            &key_event.logical_key,
            self.modifiers,
            key_event.text.as_deref(),
        );
        self.send_input(bytes);
    }

    fn paste_clipboard(&self) {
        if let Some(pty) = &self.pty
            && let Ok(mut clipboard) = arboard::Clipboard::new()
            && let Ok(text) = clipboard.get_text()
        {
            let _ = pty.input_tx.send(b"\x1b[200~".to_vec());
            let _ = pty.input_tx.send(text.into_bytes());
            let _ = pty.input_tx.send(b"\x1b[201~".to_vec());
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Poll);

        let attrs = Window::default_attributes()
            .with_title(self.cfg.window.title.clone())
            .with_transparent(true)
            .with_decorations(self.cfg.window.decorations)
            .with_inner_size(LogicalSize::new(
                self.cfg.window.width,
                self.cfg.window.height,
            ));

        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("window creation failed"),
        );
        let mut renderer = pollster::block_on(Renderer::new(window.clone(), &self.cfg))
            .expect("renderer init failed");

        let (cols, rows) = renderer.grid_size();

        let terminal = TerminalState::new(cols as usize, rows as usize);
        let pty = PtyBridge::spawn(
            PtyDimensions { cols, rows },
            &self.cfg.shell.term,
            &self.cfg.shell.colorterm,
        )
        .expect("pty init failed");

        renderer.resize(window.inner_size().width, window.inner_size().height);

        self.window = Some(window);
        self.renderer = Some(renderer);
        self.terminal = Some(terminal);
        self.pty = Some(pty);
        self.next_frame_at = Instant::now();
        self.needs_redraw = true;

        if let Some(w) = &self.window {
            w.request_redraw();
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
            WindowEvent::RedrawRequested => {
                if let (Some(pty), Some(term)) = (&self.pty, &self.terminal) {
                    let mut received_output = false;
                    while let Ok(bytes) = pty.output_rx.try_recv() {
                        received_output = true;
                        term.process_bytes(&bytes);
                    }
                    if received_output {
                        self.needs_redraw = true;
                    }
                }

                if let (Some(renderer), Some(term)) = (&mut self.renderer, &self.terminal) {
                    let snapshot = term.snapshot();
                    if let Err(err) = renderer.render(&snapshot) {
                        log::error!("render error: {err:#}");
                    }
                }
                self.needs_redraw = false;
                self.next_frame_at = Instant::now() + self.frame_interval;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.handle_keyboard(event);
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.modifiers = mods.state();
            }
            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size.width, size.height);
                    let (cols, rows) = renderer.grid_size();
                    if let Some(term) = &self.terminal {
                        term.resize(cols as usize, rows as usize);
                    }
                    if let Some(pty) = &self.pty {
                        pty.resize(cols, rows);
                    }
                    self.needs_redraw = true;
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window
            && (self.needs_redraw || Instant::now() >= self.next_frame_at)
        {
            window.request_redraw();
        }
    }
}

fn key_to_bytes(key: &Key, mods: ModifiersState, text: Option<&str>) -> Vec<u8> {
    if mods.control_key() {
        if let Key::Character(c) = key
            && let Some(ch) = c.chars().next()
        {
            let lower = ch.to_ascii_lowercase();
            if lower.is_ascii_lowercase() {
                return vec![lower as u8 - b'a' + 1];
            }
        }

        return match key {
            Key::Named(NamedKey::Space) => vec![0x00],
            _ => vec![],
        };
    }

    if mods.alt_key() {
        let mut bytes = key_to_bytes(key, ModifiersState::empty(), text);
        if !bytes.is_empty() {
            bytes.insert(0, 0x1b);
            return bytes;
        }
    }

    if let Some(txt) = text
        && !txt.is_empty()
        && !txt.chars().any(|c| c.is_control())
    {
        return txt.as_bytes().to_vec();
    }

    match key {
        Key::Named(NamedKey::Enter) => b"\r".to_vec(),
        Key::Named(NamedKey::Tab) => b"\t".to_vec(),
        Key::Named(NamedKey::Escape) => b"\x1b".to_vec(),
        Key::Named(NamedKey::Backspace) => b"\x7f".to_vec(),
        Key::Named(NamedKey::ArrowUp) => b"\x1b[A".to_vec(),
        Key::Named(NamedKey::ArrowDown) => b"\x1b[B".to_vec(),
        Key::Named(NamedKey::ArrowRight) => b"\x1b[C".to_vec(),
        Key::Named(NamedKey::ArrowLeft) => b"\x1b[D".to_vec(),
        Key::Named(NamedKey::Delete) => b"\x1b[3~".to_vec(),
        Key::Named(NamedKey::Home) => b"\x1b[H".to_vec(),
        Key::Named(NamedKey::End) => b"\x1b[F".to_vec(),
        Key::Named(NamedKey::PageUp) => b"\x1b[5~".to_vec(),
        Key::Named(NamedKey::PageDown) => b"\x1b[6~".to_vec(),
        Key::Named(NamedKey::F1) => b"\x1bOP".to_vec(),
        Key::Named(NamedKey::F2) => b"\x1bOQ".to_vec(),
        Key::Named(NamedKey::F3) => b"\x1bOR".to_vec(),
        Key::Named(NamedKey::F4) => b"\x1bOS".to_vec(),
        Key::Named(NamedKey::F5) => b"\x1b[15~".to_vec(),
        Key::Named(NamedKey::F6) => b"\x1b[17~".to_vec(),
        Key::Named(NamedKey::F7) => b"\x1b[18~".to_vec(),
        Key::Named(NamedKey::F8) => b"\x1b[19~".to_vec(),
        Key::Named(NamedKey::F9) => b"\x1b[20~".to_vec(),
        Key::Named(NamedKey::F10) => b"\x1b[21~".to_vec(),
        Key::Named(NamedKey::F11) => b"\x1b[23~".to_vec(),
        Key::Named(NamedKey::F12) => b"\x1b[24~".to_vec(),
        _ => vec![],
    }
}
