use parking_lot::Mutex;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone)]
pub struct TerminalState {
    parser: Arc<Mutex<vt100::Parser>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StyledSpan {
    pub text: String,
    pub fg: [u8; 3],
    pub bold: bool,
}

#[derive(Clone)]
pub struct RenderSnapshot {
    pub lines: Vec<String>,
    pub spans: Vec<StyledSpan>,
    pub fingerprint: u64,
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
        let (rows, cols) = screen.size();
        let (cursor_row, cursor_col) = screen.cursor_position();
        let cursor_visible = !screen.hide_cursor();

        let mut lines = Vec::with_capacity(rows as usize);
        let mut spans = Vec::new();

        for row in 0..rows {
            let mut current_text = String::new();
            let mut current_fg = [224, 228, 238];
            let mut current_bold = false;
            let mut line = String::new();

            for col in 0..cols {
                let mut ch = " ".to_string();
                let mut fg = [224, 228, 238];
                let mut bold = false;

                if let Some(cell) = screen.cell(row, col) {
                    let contents = cell.contents();
                    if !contents.is_empty() {
                        ch = contents.to_string();
                    }
                    fg = color_to_rgb(cell.fgcolor(), cell.bold());
                    bold = cell.bold();
                }

                if cursor_visible && row == cursor_row && col == cursor_col {
                    ch = "█".to_string();
                    fg = [120, 220, 255];
                    bold = true;
                }

                line.push_str(&ch);

                if current_text.is_empty() {
                    current_text.push_str(&ch);
                    current_fg = fg;
                    current_bold = bold;
                } else if current_fg == fg && current_bold == bold {
                    current_text.push_str(&ch);
                } else {
                    spans.push(StyledSpan {
                        text: current_text,
                        fg: current_fg,
                        bold: current_bold,
                    });
                    current_text = ch;
                    current_fg = fg;
                    current_bold = bold;
                }
            }

            while line.ends_with(' ') {
                line.pop();
            }
            lines.push(line);

            if !current_text.is_empty() {
                spans.push(StyledSpan {
                    text: current_text,
                    fg: current_fg,
                    bold: current_bold,
                });
            }

            if row + 1 < rows {
                spans.push(StyledSpan {
                    text: "\n".to_string(),
                    fg: [224, 228, 238],
                    bold: false,
                });
            }
        }

        let mut hasher = DefaultHasher::new();
        spans.hash(&mut hasher);
        let fingerprint = hasher.finish();

        RenderSnapshot {
            lines,
            spans,
            fingerprint,
            cursor_col: cursor_col as usize,
            cursor_row: cursor_row as usize,
        }
    }
}

fn color_to_rgb(color: vt100::Color, bold: bool) -> [u8; 3] {
    match color {
        vt100::Color::Default => {
            if bold {
                [240, 244, 252]
            } else {
                [224, 228, 238]
            }
        }
        vt100::Color::Rgb(r, g, b) => [r, g, b],
        vt100::Color::Idx(idx) => indexed_color(idx, bold),
    }
}

fn indexed_color(idx: u8, bold: bool) -> [u8; 3] {
    let ansi_normal: [[u8; 3]; 8] = [
        [12, 16, 22],
        [210, 82, 78],
        [121, 196, 106],
        [224, 191, 96],
        [92, 157, 255],
        [202, 127, 255],
        [87, 203, 195],
        [199, 207, 222],
    ];
    let ansi_bright: [[u8; 3]; 8] = [
        [82, 94, 110],
        [255, 120, 118],
        [152, 230, 137],
        [255, 220, 132],
        [138, 186, 255],
        [223, 168, 255],
        [132, 225, 219],
        [238, 242, 249],
    ];

    match idx {
        0..=7 => {
            if bold {
                ansi_bright[idx as usize]
            } else {
                ansi_normal[idx as usize]
            }
        }
        8..=15 => ansi_bright[(idx - 8) as usize],
        16..=231 => {
            let i = idx - 16;
            let r = i / 36;
            let g = (i % 36) / 6;
            let b = i % 6;
            [scale_6cube(r), scale_6cube(g), scale_6cube(b)]
        }
        232..=255 => {
            let v = 8 + (idx - 232) * 10;
            [v, v, v]
        }
    }
}

fn scale_6cube(v: u8) -> u8 {
    if v == 0 {
        0
    } else {
        55 + (v * 40)
    }
}
