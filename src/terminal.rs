use parking_lot::RwLock;
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Clone)]
pub struct TerminalState {
    inner: Arc<RwLock<InnerTerminal>>,
}

#[derive(Clone)]
pub struct RenderSnapshot {
    pub lines: Vec<String>,
    pub cursor_col: usize,
    pub cursor_row: usize,
}

struct InnerTerminal {
    cols: usize,
    rows: usize,
    cursor_col: usize,
    cursor_row: usize,
    scrollback: VecDeque<Vec<char>>,
    parser_state: ParserState,
}

#[derive(Clone)]
enum ParserState {
    Ground,
    Escape,
    Csi(String),
}

impl TerminalState {
    pub fn new(cols: usize, rows: usize) -> Self {
        let mut scrollback = VecDeque::new();
        for _ in 0..rows {
            scrollback.push_back(vec![' '; cols]);
        }

        Self {
            inner: Arc::new(RwLock::new(InnerTerminal {
                cols,
                rows,
                cursor_col: 0,
                cursor_row: 0,
                scrollback,
                parser_state: ParserState::Ground,
            })),
        }
    }

    pub fn process_bytes(&self, bytes: &[u8]) {
        let mut inner = self.inner.write();
        for byte in bytes {
            inner.process_byte(*byte);
        }
    }

    pub fn resize(&self, cols: usize, rows: usize) {
        let mut inner = self.inner.write();
        inner.cols = cols;
        inner.rows = rows;

        for row in inner.scrollback.iter_mut() {
            if row.len() < cols {
                row.resize(cols, ' ');
            } else if row.len() > cols {
                row.truncate(cols);
            }
        }

        while inner.scrollback.len() < rows {
            inner.scrollback.push_back(vec![' '; cols]);
        }
        while inner.scrollback.len() > 5000 {
            inner.scrollback.pop_front();
        }

        inner.cursor_col = inner.cursor_col.min(cols.saturating_sub(1));
        inner.cursor_row = inner.cursor_row.min(rows.saturating_sub(1));
    }

    pub fn snapshot(&self) -> RenderSnapshot {
        let inner = self.inner.read();
        let start = inner.scrollback.len().saturating_sub(inner.rows);
        let lines = inner
            .scrollback
            .iter()
            .skip(start)
            .map(|row| {
                let mut s: String = row.iter().collect();
                while s.ends_with(' ') {
                    s.pop();
                }
                s
            })
            .collect();

        RenderSnapshot {
            lines,
            cursor_col: inner.cursor_col,
            cursor_row: inner.cursor_row.min(inner.rows.saturating_sub(1)),
        }
    }
}

impl InnerTerminal {
    fn process_byte(&mut self, byte: u8) {
        let state = self.parser_state.clone();
        match state {
            ParserState::Ground => match byte {
                0x1b => self.parser_state = ParserState::Escape,
                b'\n' => self.linefeed(),
                b'\r' => self.cursor_col = 0,
                0x08 => self.cursor_col = self.cursor_col.saturating_sub(1),
                0x09 => {
                    let next_tab = (self.cursor_col / 4 + 1) * 4;
                    self.cursor_col = next_tab.min(self.cols.saturating_sub(1));
                }
                b if (0x20..=0x7e).contains(&b) => self.put_char(b as char),
                _ => {}
            },
            ParserState::Escape => {
                if byte == b'[' {
                    self.parser_state = ParserState::Csi(String::new());
                } else {
                    self.parser_state = ParserState::Ground;
                }
            }
            ParserState::Csi(mut seq) => {
                if (0x40..=0x7e).contains(&byte) {
                    self.apply_csi(&seq, byte as char);
                    self.parser_state = ParserState::Ground;
                } else {
                    seq.push(byte as char);
                    if seq.len() > 64 {
                        self.parser_state = ParserState::Ground;
                    } else {
                        self.parser_state = ParserState::Csi(seq);
                    }
                }
            }
        }
    }

    fn ensure_row(&mut self, row: usize) {
        while self.scrollback.len() <= row {
            self.scrollback.push_back(vec![' '; self.cols]);
        }
    }

    fn linefeed(&mut self) {
        self.cursor_col = 0;
        if self.cursor_row + 1 < self.rows {
            self.cursor_row += 1;
        } else {
            self.scrollback.push_back(vec![' '; self.cols]);
        }
        while self.scrollback.len() > 5000 {
            self.scrollback.pop_front();
        }
    }

    fn put_char(&mut self, c: char) {
        let global_row = self
            .scrollback
            .len()
            .saturating_sub(self.rows)
            .saturating_add(self.cursor_row);

        self.ensure_row(global_row);
        if let Some(row) = self.scrollback.get_mut(global_row) {
            if self.cursor_col >= self.cols {
                self.linefeed();
                self.put_char(c);
                return;
            }
            row[self.cursor_col] = c;
            self.cursor_col += 1;
            if self.cursor_col >= self.cols {
                self.linefeed();
            }
        }
    }

    fn clear_screen(&mut self) {
        self.scrollback.clear();
        for _ in 0..self.rows {
            self.scrollback.push_back(vec![' '; self.cols]);
        }
        self.cursor_row = 0;
        self.cursor_col = 0;
    }

    fn apply_csi(&mut self, seq: &str, action: char) {
        let params = seq
            .split(';')
            .filter_map(|part| {
                if part.is_empty() {
                    Some(0)
                } else {
                    part.parse::<usize>().ok()
                }
            })
            .collect::<Vec<_>>();

        match action {
            'A' => {
                let n = params.first().copied().unwrap_or(1);
                self.cursor_row = self.cursor_row.saturating_sub(n);
            }
            'B' => {
                let n = params.first().copied().unwrap_or(1);
                self.cursor_row = (self.cursor_row + n).min(self.rows.saturating_sub(1));
            }
            'C' => {
                let n = params.first().copied().unwrap_or(1);
                self.cursor_col = (self.cursor_col + n).min(self.cols.saturating_sub(1));
            }
            'D' => {
                let n = params.first().copied().unwrap_or(1);
                self.cursor_col = self.cursor_col.saturating_sub(n);
            }
            'H' | 'f' => {
                let row = params.first().copied().unwrap_or(1).saturating_sub(1);
                let col = params.get(1).copied().unwrap_or(1).saturating_sub(1);
                self.cursor_row = row.min(self.rows.saturating_sub(1));
                self.cursor_col = col.min(self.cols.saturating_sub(1));
            }
            'J' => {
                if params.first().copied().unwrap_or(0) == 2 {
                    self.clear_screen();
                }
            }
            'K' => {
                let global_row = self
                    .scrollback
                    .len()
                    .saturating_sub(self.rows)
                    .saturating_add(self.cursor_row);
                if let Some(row) = self.scrollback.get_mut(global_row) {
                    for cell in row.iter_mut().skip(self.cursor_col) {
                        *cell = ' ';
                    }
                }
            }
            'm' => {}
            _ => {}
        }
    }
}
