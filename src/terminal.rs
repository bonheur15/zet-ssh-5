use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor};
use parking_lot::Mutex;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone)]
pub struct TerminalState {
    inner: Arc<Mutex<TerminalInner>>,
}

struct TerminalInner {
    term: Term<VoidListener>,
    parser: Processor,
}

#[derive(Clone, Copy)]
struct TermSize {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

#[derive(Clone, Copy)]
struct RenderCell {
    ch: char,
    fg: [u8; 3],
    bg: [u8; 4],
    bold: bool,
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
        let columns = cols.max(2);
        let screen_lines = rows.max(1);
        let size = TermSize {
            columns,
            screen_lines,
        };
        let term = Term::new(Config::default(), &size, VoidListener);

        Self {
            inner: Arc::new(Mutex::new(TerminalInner {
                term,
                parser: Processor::default(),
            })),
        }
    }

    pub fn process_bytes(&self, bytes: &[u8]) {
        let mut inner = self.inner.lock();
        let TerminalInner { term, parser } = &mut *inner;
        parser.advance(term, bytes);
    }

    pub fn resize(&self, cols: usize, rows: usize) {
        let mut inner = self.inner.lock();
        let size = TermSize {
            columns: cols.max(2),
            screen_lines: rows.max(1),
        };
        inner.term.resize(size);
    }

    pub fn snapshot(&self) -> RenderSnapshot {
        let inner = self.inner.lock();
        let content = inner.term.renderable_content();
        let cols = inner.term.columns();
        let rows = inner.term.screen_lines();

        let default_bg_rgb = resolve_color(
            Color::Named(NamedColor::Background),
            content.colors,
            DEFAULT_BG,
            false,
        );
        let default_fg = resolve_color(
            Color::Named(NamedColor::Foreground),
            content.colors,
            DEFAULT_FG,
            true,
        );

        let mut cells = vec![
            RenderCell {
                ch: ' ',
                fg: default_fg,
                bg: [0, 0, 0, 0],
                bold: false,
            };
            rows * cols
        ];

        for indexed in content.display_iter {
            let line = indexed.point.line.0;
            let col = indexed.point.column.0;
            if line < 0 {
                continue;
            }
            let row = line as usize;
            if row >= rows || col >= cols {
                continue;
            }

            let cell = indexed.cell;
            let idx = row * cols + col;

            let mut ch = cell.c;
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                ch = ' ';
            }

            let bold = cell.flags.intersects(Flags::BOLD | Flags::DIM_BOLD);
            let mut fg = resolve_color(cell.fg, content.colors, default_fg, bold);
            let mut bg_rgb = resolve_color(cell.bg, content.colors, default_bg_rgb, false);
            let mut bg = if matches!(cell.bg, Color::Named(NamedColor::Background)) {
                [0, 0, 0, 0]
            } else {
                [bg_rgb[0], bg_rgb[1], bg_rgb[2], 255]
            };

            if cell.flags.contains(Flags::INVERSE) {
                let old_fg = fg;
                let resolved_bg = if bg[3] == 0 {
                    default_bg_rgb
                } else {
                    [bg[0], bg[1], bg[2]]
                };
                fg = resolved_bg;
                bg = [old_fg[0], old_fg[1], old_fg[2], 255];
            }

            cells[idx] = RenderCell { ch, fg, bg, bold };
            bg_rgb = resolve_color(cell.bg, content.colors, default_bg_rgb, false);
            let _ = bg_rgb;
        }

        if content.cursor.shape != CursorShape::Hidden {
            let row = content.cursor.point.line.0;
            let col = content.cursor.point.column.0;
            if row >= 0 {
                let row = row as usize;
                if row < rows && col < cols {
                    let idx = row * cols + col;
                    cells[idx].bg = [125, 224, 255, 255];
                    cells[idx].fg = [6, 22, 30];
                    cells[idx].bold = true;
                    if cells[idx].ch == ' ' {
                        cells[idx].ch = '▏';
                    }
                }
            }
        }

        let mut spans = Vec::new();
        let mut backgrounds = Vec::new();

        for row in 0..rows {
            backgrounds.push(BackgroundRun {
                row: row as u16,
                col: 0,
                len: cols as u16,
                color: [default_bg_rgb[0], default_bg_rgb[1], default_bg_rgb[2], 255],
            });

            let mut text_run = String::new();
            let mut run_fg = default_fg;
            let mut run_bold = false;

            let mut bg_open = false;
            let mut bg_start = 0_usize;
            let mut bg_color = [0, 0, 0, 0];

            for col in 0..cols {
                let c = cells[row * cols + col];

                if text_run.is_empty() {
                    text_run.push(c.ch);
                    run_fg = c.fg;
                    run_bold = c.bold;
                } else if run_fg == c.fg && run_bold == c.bold {
                    text_run.push(c.ch);
                } else {
                    spans.push(StyledSpan {
                        text: text_run,
                        fg: run_fg,
                        bold: run_bold,
                    });
                    text_run = c.ch.to_string();
                    run_fg = c.fg;
                    run_bold = c.bold;
                }

                let has_bg = c.bg[3] > 0;
                if has_bg {
                    if !bg_open {
                        bg_open = true;
                        bg_start = col;
                        bg_color = c.bg;
                    } else if bg_color != c.bg {
                        backgrounds.push(BackgroundRun {
                            row: row as u16,
                            col: bg_start as u16,
                            len: (col - bg_start) as u16,
                            color: bg_color,
                        });
                        bg_start = col;
                        bg_color = c.bg;
                    }
                } else if bg_open {
                    backgrounds.push(BackgroundRun {
                        row: row as u16,
                        col: bg_start as u16,
                        len: (col - bg_start) as u16,
                        color: bg_color,
                    });
                    bg_open = false;
                }
            }

            if !text_run.is_empty() {
                spans.push(StyledSpan {
                    text: text_run,
                    fg: run_fg,
                    bold: run_bold,
                });
            }

            if bg_open {
                backgrounds.push(BackgroundRun {
                    row: row as u16,
                    col: bg_start as u16,
                    len: (cols - bg_start) as u16,
                    color: bg_color,
                });
            }

            if row + 1 < rows {
                spans.push(StyledSpan {
                    text: "\n".to_string(),
                    fg: default_fg,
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

fn resolve_color(
    color: Color,
    colors: &alacritty_terminal::term::color::Colors,
    default_rgb: [u8; 3],
    bright_if_named: bool,
) -> [u8; 3] {
    match color {
        Color::Spec(rgb) => [rgb.r, rgb.g, rgb.b],
        Color::Indexed(index) => {
            if let Some(rgb) = colors[index as usize] {
                [rgb.r, rgb.g, rgb.b]
            } else {
                indexed_color(index)
            }
        }
        Color::Named(mut named) => {
            if bright_if_named {
                named = named.to_bright();
            }
            if let Some(rgb) = colors[named] {
                [rgb.r, rgb.g, rgb.b]
            } else {
                fallback_named_color(named).unwrap_or(default_rgb)
            }
        }
    }
}

fn fallback_named_color(named: NamedColor) -> Option<[u8; 3]> {
    match named {
        NamedColor::Black => Some([12, 16, 22]),
        NamedColor::Red => Some([210, 82, 78]),
        NamedColor::Green => Some([121, 196, 106]),
        NamedColor::Yellow => Some([224, 191, 96]),
        NamedColor::Blue => Some([92, 157, 255]),
        NamedColor::Magenta => Some([202, 127, 255]),
        NamedColor::Cyan => Some([87, 203, 195]),
        NamedColor::White => Some([199, 207, 222]),
        NamedColor::BrightBlack => Some([82, 94, 110]),
        NamedColor::BrightRed => Some([255, 120, 118]),
        NamedColor::BrightGreen => Some([152, 230, 137]),
        NamedColor::BrightYellow => Some([255, 220, 132]),
        NamedColor::BrightBlue => Some([138, 186, 255]),
        NamedColor::BrightMagenta => Some([223, 168, 255]),
        NamedColor::BrightCyan => Some([132, 225, 219]),
        NamedColor::BrightWhite => Some([238, 242, 249]),
        NamedColor::Foreground | NamedColor::BrightForeground => Some(DEFAULT_FG),
        NamedColor::Background => Some(DEFAULT_BG),
        NamedColor::Cursor => Some([125, 224, 255]),
        NamedColor::DimBlack => Some([8, 11, 15]),
        NamedColor::DimRed => Some([143, 57, 54]),
        NamedColor::DimGreen => Some([85, 138, 74]),
        NamedColor::DimYellow => Some([157, 134, 67]),
        NamedColor::DimBlue => Some([64, 110, 178]),
        NamedColor::DimMagenta => Some([141, 88, 178]),
        NamedColor::DimCyan => Some([60, 141, 136]),
        NamedColor::DimWhite | NamedColor::DimForeground => Some([145, 153, 168]),
    }
}

fn indexed_color(idx: u8) -> [u8; 3] {
    match idx {
        0..=7 => [
            [12, 16, 22],
            [210, 82, 78],
            [121, 196, 106],
            [224, 191, 96],
            [92, 157, 255],
            [202, 127, 255],
            [87, 203, 195],
            [199, 207, 222],
        ][idx as usize],
        8..=15 => [
            [82, 94, 110],
            [255, 120, 118],
            [152, 230, 137],
            [255, 220, 132],
            [138, 186, 255],
            [223, 168, 255],
            [132, 225, 219],
            [238, 242, 249],
        ][(idx - 8) as usize],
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
