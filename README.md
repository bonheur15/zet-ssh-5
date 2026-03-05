# zet-ssh

`zet-ssh` is a GPU-accelerated desktop terminal emulator written in Rust with a glassy modern look.

## Features

- Native PTY shell bridge with resize support
- Keyboard mapping for terminal control keys and function keys
- Bracketed paste (`Ctrl+Shift+V`)
- VT-style terminal parser with scrollback
- `winit + wgpu + glyphon` rendering path
- Animated glass shader background
- Config file support from `~/.config/zet-ssh/config.toml`

## Run

```bash
cargo run
```

## Build release

```bash
cargo build --release
```

## Config

Create `~/.config/zet-ssh/config.toml`:

```toml
[window]
width = 1220
height = 760
decorations = false
title = "zet-ssh"

[font]
family = "JetBrains Mono"
size = 15.0
line_height = 22.0

[shell]
term = "xterm-256color"
colorterm = "truecolor"

[render]
opacity = 0.88
noise = 0.022
fps = 120
```
