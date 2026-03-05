use parking_lot::Mutex;
use std::sync::Arc;

#[derive(Clone)]
pub struct TerminalState {
    parser: Arc<Mutex<vt100::Parser>>,
}

#[derive(Clone)]
pub struct RenderSnapshot {
    pub lines: Vec<String>,
    pub cursor_col: usize,
    pub cursor_row: usize,
}

impl TerminalState {
    pub fn new(cols: usize, rows: usize) -> Self {
        let rows = rows.clamp(1, u16::MAX as usize) as u16;
        let cols = cols.clamp(1, u16::MAX as usize) as u16;
        let parser = vt100::Parser::new(rows, cols, 5000);
        Self {
            parser: Arc::new(Mutex::new(parser)),
        }
    }

    pub fn process_bytes(&self, bytes: &[u8]) {
        let mut parser = self.parser.lock();
        parser.process(bytes);
    }

    pub fn resize(&self, cols: usize, rows: usize) {
        let mut parser = self.parser.lock();
        let rows = rows.clamp(1, u16::MAX as usize) as u16;
        let cols = cols.clamp(1, u16::MAX as usize) as u16;
        parser.screen_mut().set_size(rows, cols);
    }

    pub fn snapshot(&self) -> RenderSnapshot {
        let parser = self.parser.lock();
        let screen = parser.screen();
        let (_, cols) = screen.size();
        let lines = screen.rows(0, cols).collect::<Vec<_>>();

        let (cursor_row, cursor_col) = screen.cursor_position();
        RenderSnapshot {
            lines,
            cursor_col: cursor_col as usize,
            cursor_row: cursor_row as usize,
        }
    }
}
