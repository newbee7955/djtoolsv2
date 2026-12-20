//! Renderer-independent theme contract. All colors are opaque 0xRRGGBB,
//! all lengths are logical pixels. No GPUI, window creation or profile decryption.
pub mod icons;
mod storage;
use serde::{Deserialize, Serialize};
pub use storage::{export, import, load, save, set_legacy, Library, Preview, Watcher};

pub const FONT: &str = "Microsoft YaHei UI";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tokens {
    pub background: u32,
    pub sidebar: u32,
    pub panel: u32,
    pub text: u32,
    pub muted: u32,
    pub border: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub button: u32,
    pub on_button: u32,
    pub selected: u32,
    pub on_selected: u32,
    pub hover: u32,
    pub pressed: u32,
    pub disabled: u32,
    pub danger: u32,
    pub warning: u32,
    pub success: u32,
    pub focus: u32,
    pub shadow: u32,
    pub dark: bool,
    pub blue: bool,
    pub font_size: i32,
    pub radius: i32,
    pub row_height: i32,
    pub gap: i32,
}
impl Default for Tokens {
    fn default() -> Self {
        Theme::default().tokens()
    }
}
impl Tokens {
    /// Subtle surface for segmented tracks, read-only info blocks, and recessed containers.
    pub fn surface_subtle(self) -> u32 {
        mix(self.panel, self.sidebar, if self.dark { 62 } else { 72 })
    }
    /// Softer divider and inner track border.
    pub fn border_subtle(self) -> u32 {
        mix(self.border, self.panel, if self.dark { 45 } else { 38 })
    }
    pub fn success_bg(self) -> u32 {
        mix(self.panel, self.success, if self.dark { 18 } else { 11 })
    }
    pub fn warning_bg(self) -> u32 {
        mix(self.panel, self.warning, if self.dark { 18 } else { 11 })
    }
    pub fn danger_bg(self) -> u32 {
        mix(self.panel, self.danger, if self.dark { 18 } else { 10 })
    }
    pub fn on_success_bg(self) -> u32 {
        let bg = self.success_bg();
        readable(self.success, foreground(bg), &[bg])
    }
    pub fn on_warning_bg(self) -> u32 {
        let bg = self.warning_bg();
        readable(self.warning, foreground(bg), &[bg])
    }
    pub fn on_danger_bg(self) -> u32 {
        let bg = self.danger_bg();
        readable(self.danger, foreground(bg), &[bg])
    }
}

/// Strict, portable JSON form. Packed colors never include alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Color(u32);
impl TryFrom<String> for Color {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        let digits = value.strip_prefix('#').unwrap_or("");
        if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            if let Ok(n) = u32::from_str_radix(digits, 16) {
                return Ok(Self(n));
            }
        }
        Err("颜色请使用 #RRGGBB 格式")
    }
}
impl From<Color> for String {
    fn from(color: Color) -> Self {
        format!("#{:06X}", color.0)
    }
}
impl Color {
    pub fn rgb(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Base {
    System,
    #[default]
    Light,
    Dark,
    Blue,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Compact,
    #[default]
    Normal,
    Relaxed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Colors {
    pub accent: Option<Color>,
    pub background: Option<Color>,
    pub sidebar: Option<Color>,
    pub panel: Option<Color>,
    pub text: Option<Color>,
    pub muted: Option<Color>,
    pub border: Option<Color>,
    pub button: Option<Color>,
    pub selected: Option<Color>,
    pub hover: Option<Color>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub version: u8,
    pub base: Base,
    pub density: Density,
    pub font_size: i32,
    pub radius: i32,
    pub colors: Colors,
}
impl Default for Theme {
    fn default() -> Self {
        Self {
            version: 1,
            base: Base::Light,
            density: Density::Normal,
            font_size: 14,
            radius: 8,
            colors: Colors::default(),
        }
    }
}

pub fn mix(a: u32, b: u32, percent_b: u32) -> u32 {
    let p = percent_b.min(100);
    let channel = |shift: u32| {
        ((((a >> shift) & 255) * (100 - p) + ((b >> shift) & 255) * p + 50) / 100) << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn luminance(rgb: u32) -> f64 {
    let channel = |shift: u32| {
        let c = ((rgb >> shift) & 255) as f64 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

/// WCAG contrast ratio for opaque sRGB colors.
pub fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
fn foreground(bg: u32) -> u32 {
    if contrast(bg, 0xffffff) >= contrast(bg, 0) {
        0xffffff
    } else {
        0
    }
}
fn readable(ink: u32, target: u32, surfaces: &[u32]) -> u32 {
    for step in 0..20 {
        let color = mix(ink, target, step * 5);
        if surfaces.iter().all(|&s| contrast(color, s) >= 4.5) {
            return color;
        }
    }
    target
}

impl Theme {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("不支持此主题版本，仅支持版本 1".into());
        }
        if !(12..=18).contains(&self.font_size) || !(0..=16).contains(&self.radius) {
            return Err("字号需为 12–18，圆角需为 0–16".into());
        }
        for dark in [false, true] {
            let t = self.resolve(dark);
            for (role, ink) in [("主文字", t.text), ("次文字", t.muted)] {
                for (surface, bg) in [
                    ("背景", t.background),
                    ("侧栏", t.sidebar),
                    ("面板", t.panel),
                    ("悬停", t.hover),
                    ("按下", t.pressed),
                ] {
                    let ratio = contrast(ink, bg);
                    if ratio < 4.5 {
                        let mode = if t.dark { "深色" } else { "浅色" };
                        return Err(format!(
                            "{mode}模式下{role}与{surface}对比度 {ratio:.2}∶1，需达到 4.5∶1"
                        ));
                    }
                }
            }
            if self.base != Base::System {
                break;
            }
        }
        Ok(())
    }
    pub fn tokens(&self) -> Tokens {
        self.resolve(self.base == Base::System && storage::system_dark())
    }
    fn resolve(&self, system_dark: bool) -> Tokens {
        let dark = match self.base {
            Base::System => system_dark,
            Base::Light => false,
            _ => true,
        };
        let blue = self.base == Base::Blue;
        let c = self.colors;
        let choose = |light, black, navy| {
            if blue {
                navy
            } else if dark {
                black
            } else {
                light
            }
        };
        let field = |value: Option<Color>, fallback| value.map_or(fallback, Color::rgb);
        let background = field(c.background, choose(0xf8faf9, 0x101113, 0x0c192e));
        let sidebar = field(c.sidebar, choose(0xf3f7f5, 0x15181b, 0x0b1629));
        let panel = field(c.panel, choose(0xffffff, 0x1c1f22, 0x0e1b33));
        let text = field(c.text, choose(0x192e2a, 0xf2f6fa, 0xf2f6fa));
        let border = field(c.border, choose(0xd8e3de, 0x373c42, 0x283f5b));
        let tint = field(c.accent, choose(0x147855, 0x62d9ab, 0x88c2ff));
        let hover = field(c.hover, mix(sidebar, tint, if dark { 10 } else { 6 }));
        let pressed = mix(hover, tint, 7);
        let selected = field(c.selected, mix(panel, tint, if dark { 22 } else { 14 }));
        let surfaces = [background, panel, sidebar, hover, pressed];
        let ink = |hue| readable(hue, text, &surfaces);
        let accent = ink(tint);
        let muted = field(c.muted, ink(choose(0x556760, 0xa7b5b0, 0xadc0d4)));
        let button = field(c.button, tint);
        let (row_height, gap) = match self.density {
            Density::Compact => (40, 6),
            Density::Normal => (42, 8),
            Density::Relaxed => (44, 10),
        };
        Tokens {
            background,
            sidebar,
            panel,
            text,
            muted,
            border,
            accent,
            on_accent: foreground(accent),
            button,
            on_button: foreground(button),
            selected,
            on_selected: readable(tint, foreground(selected), &[selected]),
            hover,
            pressed,
            disabled: mix(muted, panel, 25),
            danger: ink(choose(0xb3392f, 0xffaca1, 0xffaca1)),
            warning: ink(choose(0x945309, 0xffc679, 0xffc679)),
            success: ink(choose(0x167552, 0x62d9ab, 0x62d9ab)),
            focus: accent,
            shadow: if dark { 0 } else { 0x152f23 },
            dark,
            blue,
            font_size: self.font_size,
            radius: self.radius,
            row_height,
            gap,
        }
    }
}

#[cfg(test)]
mod tests;
