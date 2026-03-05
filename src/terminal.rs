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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BackgroundRun {
    pub row: u16,
    pub col: u16,
    pub len: u16,
    pub color: [u8; 4],
}

#[derive(Clone)]
pub struct RenderSnapshot {
    pub spans: Vec<StyledSpan>,
    pub backgrounds: Vec<BackgroundRun>,
    pub fingerprint: u64,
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

        let mut spans = Vec::new();
        let mut backgrounds = Vec::new();

        for row in 0..rows {
            backgrounds.push(BackgroundRun {
                row,
                col: 0,
                len: cols,
                color: [DEFAULT_BG[0], DEFAULT_BG[1], DEFAULT_BG[2], 255],
            });

            let mut text_run = String::new();
            let mut text_fg = DEFAULT_FG;
            let mut text_bold = false;

            let mut bg_color = [0, 0, 0, 0];
            let mut bg_start = 0_u16;
            let mut bg_open = false;

            let mut row_end = 0_u16;
            for col in 0..cols {
                if let Some(cell) = screen.cell(row, col)
                    && (cell.contents() != " " || !matches!(cell.bgcolor(), vt100::Color::Default))
                {
                    row_end = col + 1;
                }
            }
            if cursor_visible && row == cursor_row {
                row_end = row_end.max(cursor_col + 1);
            }

            for col in 0..row_end {
                let (mut ch, mut fg, mut bg, mut bold, inverse) =
                    if let Some(cell) = screen.cell(row, col) {
                        let mut ch = cell.contents().to_string();
                        if ch.is_empty() {
                            ch = " ".to_string();
                        }
                        (
                            ch,
                            color_to_fg(cell.fgcolor(), cell.bold()),
                            color_to_bg(cell.bgcolor()),
                            cell.bold(),
                            cell.inverse(),
                        )
                    } else {
                        (" ".to_string(), DEFAULT_FG, [0, 0, 0, 0], false, false)
                    };

                if inverse {
                    let old_fg = fg;
                    fg = if bg[3] == 0 {
                        DEFAULT_BG
                    } else {
                        [bg[0], bg[1], bg[2]]
                    };
                    bg = [old_fg[0], old_fg[1], old_fg[2], 255];
                }

                if cursor_visible && row == cursor_row && col == cursor_col {
                    bg = [125, 224, 255, 255];
                    fg = [6, 22, 30];
                    bold = true;
                    if ch == " " {
                        ch = "▏".to_string();
                    }
                }

                if text_run.is_empty() {
                    text_run.push_str(&ch);
                    text_fg = fg;
                    text_bold = bold;
                } else if text_fg == fg && text_bold == bold {
                    text_run.push_str(&ch);
                } else {
                    spans.push(StyledSpan {
                        text: text_run,
                        fg: text_fg,
                        bold: text_bold,
                    });
                    text_run = ch;
                    text_fg = fg;
                    text_bold = bold;
                }

                let has_bg = bg[3] > 0;
                if has_bg {
                    if !bg_open {
                        bg_open = true;
                        bg_start = col;
                        bg_color = bg;
                    } else if bg_color != bg {
                        backgrounds.push(BackgroundRun {
                            row,
                            col: bg_start,
                            len: col.saturating_sub(bg_start),
                            color: bg_color,
                        });
                        bg_start = col;
                        bg_color = bg;
                    }
                } else if bg_open {
                    backgrounds.push(BackgroundRun {
                        row,
                        col: bg_start,
                        len: col.saturating_sub(bg_start),
                        color: bg_color,
                    });
                    bg_open = false;
                }
            }

            if !text_run.is_empty() {
                spans.push(StyledSpan {
                    text: text_run,
                    fg: text_fg,
                    bold: text_bold,
                });
            }
            if bg_open {
                backgrounds.push(BackgroundRun {
                    row,
                    col: bg_start,
                    len: cols.saturating_sub(bg_start),
                    color: bg_color,
                });
            }

            if row + 1 < rows {
                spans.push(StyledSpan {
                    text: "\n".to_string(),
                    fg: DEFAULT_FG,
                    bold: false,
                });
            }
        }

        let mut hasher = DefaultHasher::new();
        spans.hash(&mut hasher);
        backgrounds.hash(&mut hasher);

        RenderSnapshot {
            spans,
            backgrounds,
            fingerprint: hasher.finish(),
        }
    }
}

const DEFAULT_FG: [u8; 3] = [224, 228, 238];
const DEFAULT_BG: [u8; 3] = [9, 14, 20];

fn color_to_fg(color: vt100::Color, bold: bool) -> [u8; 3] {
    match color {
        vt100::Color::Default => {
            if bold {
                [240, 244, 252]
            } else {
                DEFAULT_FG
            }
        }
        vt100::Color::Rgb(r, g, b) => [r, g, b],
        vt100::Color::Idx(idx) => indexed_color(idx, bold),
    }
}

fn color_to_bg(color: vt100::Color) -> [u8; 4] {
    match color {
        vt100::Color::Default => [0, 0, 0, 0],
        vt100::Color::Rgb(r, g, b) => [r, g, b, 255],
        vt100::Color::Idx(idx) => {
            let [r, g, b] = indexed_color(idx, false);
            [r, g, b, 255]
        }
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
    if v == 0 { 0 } else { 55 + (v * 40) }
}
