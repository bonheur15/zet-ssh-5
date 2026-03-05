use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub window: WindowConfig,
    #[serde(default)]
    pub font: FontConfig,
    #[serde(default)]
    pub shell: ShellConfig,
    #[serde(default)]
    pub render: RenderConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            window: WindowConfig::default(),
            font: FontConfig::default(),
            shell: ShellConfig::default(),
            render: RenderConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct WindowConfig {
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    #[serde(default)]
    pub decorations: bool,
    #[serde(default = "default_title")]
    pub title: String,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            width: default_width(),
            height: default_height(),
            decorations: false,
            title: default_title(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct FontConfig {
    #[serde(default = "default_font_family")]
    pub family: String,
    #[serde(default = "default_font_size")]
    pub size: f32,
    #[serde(default = "default_line_height")]
    pub line_height: f32,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            family: default_font_family(),
            size: default_font_size(),
            line_height: default_line_height(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ShellConfig {
    #[serde(default = "default_term")]
    pub term: String,
    #[serde(default = "default_colorterm")]
    pub colorterm: String,
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            term: default_term(),
            colorterm: default_colorterm(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct RenderConfig {
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default = "default_noise")]
    pub noise: f32,
    #[serde(default = "default_fps")]
    pub fps: u32,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            opacity: default_opacity(),
            noise: default_noise(),
            fps: default_fps(),
        }
    }
}

fn default_width() -> u32 {
    1220
}
fn default_height() -> u32 {
    760
}
fn default_title() -> String {
    "zet-ssh".to_string()
}
fn default_font_family() -> String {
    "JetBrains Mono".to_string()
}
fn default_font_size() -> f32 {
    15.0
}
fn default_line_height() -> f32 {
    22.0
}
fn default_term() -> String {
    "xterm-256color".to_string()
}
fn default_colorterm() -> String {
    "truecolor".to_string()
}
fn default_opacity() -> f32 {
    0.88
}
fn default_noise() -> f32 {
    0.022
}
fn default_fps() -> u32 {
    120
}

impl AppConfig {
    pub fn load() -> Self {
        let mut path = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        path.push("zet-ssh");
        path.push("config.toml");

        match fs::read_to_string(path) {
            Ok(raw) => toml::from_str::<AppConfig>(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }
}
