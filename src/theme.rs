//! Color palettes, ANSI 24-bit/256/$NO_COLOR resolution, and icon sets.

use std::ffi::OsString;
use std::fmt;
use std::num::ParseIntError;

use serde::{
    Deserialize,
    Serialize,
};

/// A concrete terminal color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    /// 24-bit red, green and blue. Under [`ResolvedColorMode::Ansi256`] it is
    /// written as the index [`rgb_to_ansi256`] gives.
    Rgb(u8, u8, u8),
    /// An index into the xterm 256-color palette.
    Ansi256(u8),
    /// The terminal's default color.
    Reset,
}

impl Color {
    /// [`Color::Rgb`] from its red, green and blue.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::Rgb(r, g, b)
    }

    /// [`Color::Ansi256`] from its index.
    pub const fn ansi256(idx: u8) -> Self {
        Self::Ansi256(idx)
    }

    /// The color that is drawn for this one under `mode`; `None` is the
    /// terminal's default.
    pub(crate) fn in_color_mode(self, mode: ResolvedColorMode) -> Option<Self> {
        match (self, mode) {
            (Self::Reset, _) | (_, ResolvedColorMode::None) => None,
            (Self::Rgb(r, g, b), ResolvedColorMode::Ansi256) => {
                Some(Self::Ansi256(rgb_to_ansi256(r, g, b)))
            }
            (Self::Rgb(..), ResolvedColorMode::TrueColor) | (Self::Ansi256(_), _) => Some(self),
        }
    }
}

/// Foreground, background, and text modifiers for a rendered run.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// `None` is the terminal's default, as for `bg`.
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: bool,
}

impl Style {
    /// Text in `color` on the default background, not bold. [`Color::Reset`]
    /// becomes `None`.
    pub const fn fg(color: Color) -> Self {
        Self {
            fg: match color {
                Color::Reset => None,
                other => Some(other),
            },
            bg: None,
            bold: false,
        }
    }

    /// Text in `fg` on `bg`. [`Color::Reset`] becomes `None` in either.
    pub const fn fg_bg(fg: Color, bg: Color, bold: bool) -> Self {
        Self {
            fg: match fg {
                Color::Reset => None,
                other => Some(other),
            },
            bg: match bg {
                Color::Reset => None,
                other => Some(other),
            },
            bold,
        }
    }

    /// This style as it is drawn under `mode`: each color reduced to that depth,
    /// never [`Color::Reset`], and nothing at all, bold included, under
    /// [`ResolvedColorMode::None`].
    pub(crate) fn in_color_mode(self, mode: ResolvedColorMode) -> Self {
        Self {
            fg: self.fg.and_then(|color| color.in_color_mode(mode)),
            bg: self.bg.and_then(|color| color.in_color_mode(mode)),
            bold: self.bold && mode != ResolvedColorMode::None,
        }
    }
}

/// Configured color emission policy.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorMode {
    /// What the environment says the terminal can show; see
    /// [`ResolvedColorMode`]. Under Antigravity CLI, [`render`] lowers 24-bit
    /// color to the 256-color palette.
    ///
    /// [`render`]: crate::render::render
    #[default]
    Auto,
    /// 24-bit color whatever the environment says, `$NO_COLOR` included.
    Always,
    /// The 256-color palette, whatever the environment says.
    #[serde(rename = "256")]
    Ansi256,
    Never,
}

/// Effective color depth after inspecting environment variables (`$NO_COLOR`,
/// `$COLORTERM`, `$WT_SESSION`, `$TERM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedColorMode {
    TrueColor,
    Ansi256,
    /// Plain text, with no escape sequence at all.
    None,
}

/// Resolve effective color depth using the live process environment.
pub fn resolve_color_mode(mode: ColorMode) -> ResolvedColorMode {
    resolve_color_mode_with(mode, |k| std::env::var_os(k))
}

/// Pure testable color-mode resolver.
pub fn resolve_color_mode_with(
    mode: ColorMode,
    env: impl Fn(&str) -> Option<OsString>,
) -> ResolvedColorMode {
    match mode {
        ColorMode::Never => ResolvedColorMode::None,
        ColorMode::Always => ResolvedColorMode::TrueColor,
        ColorMode::Ansi256 => ResolvedColorMode::Ansi256,
        ColorMode::Auto => {
            if env("NO_COLOR").is_some_and(|v| !v.is_empty()) {
                return ResolvedColorMode::None;
            }
            // A `TERM` or `COLORTERM` that is not UTF-8 counts as unset.
            let term = env("TERM")
                .and_then(|v| v.into_string().ok())
                .unwrap_or_default();
            if term.eq_ignore_ascii_case("dumb") {
                return ResolvedColorMode::None;
            }
            let colorterm = env("COLORTERM")
                .and_then(|v| v.into_string().ok())
                .unwrap_or_default();
            if colorterm.eq_ignore_ascii_case("truecolor")
                || colorterm.eq_ignore_ascii_case("24bit")
                || env("WT_SESSION").is_some_and(|v| !v.is_empty())
            {
                return ResolvedColorMode::TrueColor;
            }
            let term_lower = term.to_ascii_lowercase();
            if term_lower.contains("truecolor")
                || term_lower.contains("24bit")
                || term_lower.contains("kitty")
                || term_lower.contains("alacritty")
                || term_lower.contains("wezterm")
                || term_lower.contains("ghostty")
            {
                ResolvedColorMode::TrueColor
            } else {
                ResolvedColorMode::Ansi256
            }
        }
    }
}

/// Quantize a 24-bit RGB color to the nearest xterm 256-color index (6x6x6
/// color cube `16..=231` or 24-step grayscale ramp `232..=255`), skipping
/// `16..=21`: base16 terminal themes repurpose those slots, so their color
/// depends on the theme.
pub fn rgb_to_ansi256(r: u8, g: u8, b: u8) -> u8 {
    const CUBE: [u8; 6] = [0x00, 0x5f, 0x87, 0xaf, 0xd7, 0xff];

    fn nearest_cube(v: u8) -> usize {
        let mut best = 0usize;
        let mut best_dist = u16::MAX;
        for (i, &c) in CUBE.iter().enumerate() {
            let d = v.abs_diff(c) as u16;
            if d < best_dist {
                best_dist = d;
                best = i;
            }
        }
        best
    }

    let mut ri = nearest_cube(r);
    let mut gi = nearest_cube(g);
    let bi = nearest_cube(b);
    // Red and green both at level 0 is a base16 slot (`16..=21`). Distance is
    // a sum over channels, so the nearest allowed cube cell raises whichever
    // of red and green costs less to level 1 (red on a tie).
    if ri == 0 && gi == 0 {
        let sq = |d: u8| u32::from(d) * u32::from(d);
        let cost = |v: u8| sq(v.abs_diff(CUBE[1])) - sq(v);
        if cost(r) <= cost(g) {
            ri = 1;
        } else {
            gi = 1;
        }
    }
    let cube_idx = 16 + 36 * ri as u8 + 6 * gi as u8 + bi as u8;
    let cube_dist = sq_dist(r, g, b, CUBE[ri], CUBE[gi], CUBE[bi]);

    let avg = ((r as u16 + g as u16 + b as u16) / 3) as u8;
    let gray_step = if avg < 8 {
        0u8
    } else if avg > 238 {
        23u8
    } else {
        (avg - 8 + 5) / 10
    };
    let gray_val = 8 + gray_step * 10;
    let gray_dist = sq_dist(r, g, b, gray_val, gray_val, gray_val);

    if gray_dist < cube_dist {
        232 + gray_step
    } else {
        cube_idx
    }
}

fn sq_dist(r1: u8, g1: u8, b1: u8, r2: u8, g2: u8, b2: u8) -> u32 {
    let dr = r1.abs_diff(r2) as u32;
    let dg = g1.abs_diff(g2) as u32;
    let db = b1.abs_diff(b2) as u32;
    dr * dr + dg * dg + db * db
}

/// Built-in color theme presets.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePreset {
    #[default]
    Tokyonight,
    TokyonightStorm,
    /// The only preset made of 256-color indices alone.
    Classic,
    CatppuccinMocha,
    Nord,
}

/// User-facing color value accepted in TOML (`"#7aa2f7"`, `75`, `"ansi256:75"`,
/// `"none"`, or named palette tokens).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorSpec {
    /// Any form but the bare number, unchecked until [`ColorSpec::resolve`].
    Text(String),
    /// An index into the xterm 256-color palette.
    Index(u8),
}

impl<'de> Deserialize<'de> for ColorSpec {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Visitor;

        impl serde::de::Visitor<'_> for Visitor {
            type Value = ColorSpec;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a #rrggbb hex string, named color, or 0..=255 ANSI-256 index")
            }

            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                u8::try_from(v)
                    .map(ColorSpec::Index)
                    .map_err(|_| E::custom(format!("ANSI-256 color index {v} out of 0..=255")))
            }

            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                u8::try_from(v)
                    .map(ColorSpec::Index)
                    .map_err(|_| E::custom(format!("ANSI-256 color index {v} out of 0..=255")))
            }

            fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<Self::Value, E> {
                Ok(ColorSpec::Text(s.to_string()))
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

/// Serialize back into the TOML form [`ColorSpec`] accepts, so a configuration
/// can be merged with an override table and reparsed.
impl Serialize for ColorSpec {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Text(raw) => serializer.serialize_str(raw),
            Self::Index(idx) => serializer.serialize_u8(*idx),
        }
    }
}

impl ColorSpec {
    /// Parse this spec into a concrete [`Color`].
    ///
    /// # Errors
    ///
    /// If the text is none of the forms a color can take.
    pub fn resolve(&self, base: &Palette) -> Result<Color, ColorError> {
        match self {
            Self::Index(n) => Ok(Color::Ansi256(*n)),
            Self::Text(raw) => parse_color_str(raw, base),
        }
    }
}

/// Error of [`ColorSpec::resolve`]. Each variant holds the text as configured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorError {
    /// It starts with `#` but is not `#rrggbb`.
    Hex { raw: String },
    /// It starts with `ansi256:` but no index in `0..=255` follows.
    Ansi256Index { raw: String, err: ParseIntError },
    /// It is neither of these, nor an index or a known name.
    Unrecognized { raw: String },
}

impl fmt::Display for ColorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hex { raw } => write!(f, "invalid hex color '{raw}' (expected #rrggbb)"),
            Self::Ansi256Index { raw, .. } => write!(f, "invalid ansi256 index in '{raw}'"),
            Self::Unrecognized { raw } => write!(
                f,
                "unrecognized color '{raw}' (expected #rrggbb, ansi256:N, 0..=255, or named color)"
            ),
        }
    }
}

impl std::error::Error for ColorError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Ansi256Index { err, .. } => Some(err),
            Self::Hex { .. } | Self::Unrecognized { .. } => None,
        }
    }
}

fn parse_color_str(raw: &str, base: &Palette) -> Result<Color, ColorError> {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix('#') {
        let invalid = || ColorError::Hex {
            raw: raw.to_string(),
        };
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| invalid())?;
        let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| invalid())?;
        let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| invalid())?;
        return Ok(Color::Rgb(r, g, b));
    }

    if let Some(rest) = s.strip_prefix("ansi256:") {
        let idx = rest
            .trim()
            .parse::<u8>()
            .map_err(|err| ColorError::Ansi256Index {
                raw: raw.to_string(),
                err,
            })?;
        return Ok(Color::Ansi256(idx));
    }

    if let Ok(idx) = s.parse::<u8>() {
        return Ok(Color::Ansi256(idx));
    }

    match s.to_ascii_lowercase().as_str() {
        "none" | "reset" | "default" => Ok(Color::Reset),
        "blue" => Ok(base.dir),
        "purple" | "magenta" => Ok(base.git),
        "cyan" => Ok(base.tokens_in),
        "pink" => Ok(base.tokens_out),
        "green" => Ok(base.model),
        "red" => Ok(base.effort),
        "yellow" | "orange" => Ok(base.tasks),
        "dim" | "grey" | "gray" => Ok(base.separator),
        "fg" => Ok(base.session),
        "bg" => Ok(base.context_empty_bg),
        _ => Err(ColorError::Unrecognized {
            raw: raw.to_string(),
        }),
    }
}

/// Complete resolved color palette for all statusline roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub dir: Color,
    pub git: Color,
    pub tokens_in: Color,
    pub tokens_out: Color,
    /// The used share of the context gauge, until it is full enough for the
    /// warn or critical colors.
    pub context_filled_bg: Color,
    pub context_filled_fg: Color,
    pub context_warn_bg: Color,
    pub context_warn_fg: Color,
    pub context_critical_bg: Color,
    pub context_critical_fg: Color,
    /// The unfilled share of the context gauge and of the quota gauges.
    pub context_empty_bg: Color,
    pub context_empty_fg: Color,
    pub model: Color,
    /// The `provider://` in front of the model.
    pub provider: Color,
    pub effort: Color,
    pub subagents: Color,
    pub background: Color,
    pub tasks: Color,
    /// A quota window with too much left for `quota_warn` or `quota_critical`.
    pub quota_ok: Color,
    pub quota_warn: Color,
    pub quota_critical: Color,
    pub cost: Color,
    pub session: Color,
    pub sandbox: Color,
    pub vim: Color,
    pub mode: Color,
    pub ttft: Color,
    pub separator: Color,
}

impl Palette {
    /// The preset's own colors, before any `[palette]` override; see
    /// [`Config::resolve_palette`].
    ///
    /// [`Config::resolve_palette`]: crate::config::Config::resolve_palette
    pub const fn for_preset(preset: ThemePreset) -> Self {
        match preset {
            ThemePreset::Tokyonight => Self {
                dir: Color::rgb(0x7a, 0xa2, 0xf7),
                git: Color::rgb(0xbb, 0x9a, 0xf7),
                tokens_in: Color::rgb(0x7d, 0xcf, 0xff),
                tokens_out: Color::rgb(0xf5, 0xaa, 0xe2),
                context_filled_bg: Color::rgb(0x1d, 0x59, 0x6b),
                context_filled_fg: Color::rgb(0xe6, 0xed, 0xf3),
                context_warn_bg: Color::rgb(0xe0, 0xaf, 0x68),
                context_warn_fg: Color::rgb(0x16, 0x16, 0x1e),
                context_critical_bg: Color::rgb(0xf7, 0x76, 0x8e),
                context_critical_fg: Color::rgb(0x16, 0x16, 0x1e),
                context_empty_bg: Color::rgb(0x29, 0x2e, 0x42),
                context_empty_fg: Color::rgb(0xa9, 0xb1, 0xd6),
                model: Color::rgb(0x9e, 0xce, 0x6a),
                provider: Color::rgb(0x73, 0x7a, 0xa2),
                effort: Color::rgb(0xf7, 0x76, 0x8e),
                subagents: Color::rgb(0x7d, 0xcf, 0xff),
                background: Color::rgb(0x2a, 0xc3, 0xde),
                tasks: Color::rgb(0xe0, 0xaf, 0x68),
                quota_ok: Color::rgb(0x9e, 0xce, 0x6a),
                quota_warn: Color::rgb(0xe0, 0xaf, 0x68),
                quota_critical: Color::rgb(0xf7, 0x76, 0x8e),
                cost: Color::rgb(0xe0, 0xaf, 0x68),
                session: Color::rgb(0xa9, 0xb1, 0xd6),
                sandbox: Color::rgb(0xbb, 0x9a, 0xf7),
                vim: Color::rgb(0x9e, 0xce, 0x6a),
                mode: Color::rgb(0xbb, 0x9a, 0xf7),
                ttft: Color::rgb(0x73, 0x7a, 0xa2),
                separator: Color::rgb(0x56, 0x5f, 0x89),
            },
            ThemePreset::TokyonightStorm => Self {
                context_empty_bg: Color::rgb(0x2e, 0x34, 0x4e),
                separator: Color::rgb(0x63, 0x6d, 0xa6),
                ..Self::for_preset(ThemePreset::Tokyonight)
            },
            ThemePreset::Classic => Self {
                dir: Color::ansi256(75),
                git: Color::ansi256(141),
                tokens_in: Color::ansi256(117),
                tokens_out: Color::ansi256(213),
                context_filled_bg: Color::ansi256(30),
                context_filled_fg: Color::ansi256(255),
                context_warn_bg: Color::ansi256(214),
                context_warn_fg: Color::ansi256(232),
                context_critical_bg: Color::ansi256(204),
                context_critical_fg: Color::ansi256(232),
                context_empty_bg: Color::ansi256(236),
                context_empty_fg: Color::ansi256(250),
                model: Color::ansi256(83),
                provider: Color::ansi256(244),
                effort: Color::ansi256(204),
                subagents: Color::ansi256(117),
                background: Color::ansi256(81),
                tasks: Color::ansi256(214),
                quota_ok: Color::ansi256(83),
                quota_warn: Color::ansi256(214),
                quota_critical: Color::ansi256(204),
                cost: Color::ansi256(214),
                session: Color::ansi256(250),
                sandbox: Color::ansi256(141),
                vim: Color::ansi256(83),
                mode: Color::ansi256(141),
                ttft: Color::ansi256(244),
                separator: Color::ansi256(244),
            },
            ThemePreset::CatppuccinMocha => Self {
                dir: Color::rgb(0x89, 0xb4, 0xfa),
                git: Color::rgb(0xcb, 0xa6, 0xf7),
                tokens_in: Color::rgb(0x89, 0xdc, 0xeb),
                tokens_out: Color::rgb(0xf5, 0xc2, 0xe7),
                context_filled_bg: Color::rgb(0x1e, 0x66, 0x6f),
                context_filled_fg: Color::rgb(0xcd, 0xd6, 0xf4),
                context_warn_bg: Color::rgb(0xf9, 0xe2, 0xaf),
                context_warn_fg: Color::rgb(0x11, 0x11, 0x1b),
                context_critical_bg: Color::rgb(0xf3, 0x8b, 0xa8),
                context_critical_fg: Color::rgb(0x11, 0x11, 0x1b),
                context_empty_bg: Color::rgb(0x31, 0x32, 0x44),
                context_empty_fg: Color::rgb(0xba, 0xc2, 0xde),
                model: Color::rgb(0xa6, 0xe3, 0xa1),
                provider: Color::rgb(0x6c, 0x70, 0x86),
                effort: Color::rgb(0xf3, 0x8b, 0xa8),
                subagents: Color::rgb(0x89, 0xdc, 0xeb),
                background: Color::rgb(0x94, 0xe2, 0xd5),
                tasks: Color::rgb(0xf9, 0xe2, 0xaf),
                quota_ok: Color::rgb(0xa6, 0xe3, 0xa1),
                quota_warn: Color::rgb(0xf9, 0xe2, 0xaf),
                quota_critical: Color::rgb(0xf3, 0x8b, 0xa8),
                cost: Color::rgb(0xf9, 0xe2, 0xaf),
                session: Color::rgb(0xba, 0xc2, 0xde),
                sandbox: Color::rgb(0xcb, 0xa6, 0xf7),
                vim: Color::rgb(0xa6, 0xe3, 0xa1),
                mode: Color::rgb(0xcb, 0xa6, 0xf7),
                ttft: Color::rgb(0x6c, 0x70, 0x86),
                separator: Color::rgb(0x58, 0x5b, 0x70),
            },
            ThemePreset::Nord => Self {
                dir: Color::rgb(0x81, 0xa1, 0xc1),
                git: Color::rgb(0xb4, 0x8e, 0xad),
                tokens_in: Color::rgb(0x88, 0xc0, 0xd0),
                tokens_out: Color::rgb(0xd0, 0x87, 0x70),
                context_filled_bg: Color::rgb(0x3b, 0x62, 0x70),
                context_filled_fg: Color::rgb(0xec, 0xef, 0xf4),
                context_warn_bg: Color::rgb(0xeb, 0xcb, 0x8b),
                context_warn_fg: Color::rgb(0x2e, 0x34, 0x40),
                context_critical_bg: Color::rgb(0xbf, 0x61, 0x6a),
                context_critical_fg: Color::rgb(0xec, 0xef, 0xf4),
                context_empty_bg: Color::rgb(0x3b, 0x42, 0x52),
                context_empty_fg: Color::rgb(0xd8, 0xde, 0xe9),
                model: Color::rgb(0xa3, 0xbe, 0x8c),
                provider: Color::rgb(0x61, 0x6e, 0x88),
                effort: Color::rgb(0xbf, 0x61, 0x6a),
                subagents: Color::rgb(0x88, 0xc0, 0xd0),
                background: Color::rgb(0x8f, 0xbc, 0xbb),
                tasks: Color::rgb(0xeb, 0xcb, 0x8b),
                quota_ok: Color::rgb(0xa3, 0xbe, 0x8c),
                quota_warn: Color::rgb(0xeb, 0xcb, 0x8b),
                quota_critical: Color::rgb(0xbf, 0x61, 0x6a),
                cost: Color::rgb(0xeb, 0xcb, 0x8b),
                session: Color::rgb(0xd8, 0xde, 0xe9),
                sandbox: Color::rgb(0xb4, 0x8e, 0xad),
                vim: Color::rgb(0xa3, 0xbe, 0x8c),
                mode: Color::rgb(0xb4, 0x8e, 0xad),
                ttft: Color::rgb(0x61, 0x6e, 0x88),
                separator: Color::rgb(0x4c, 0x56, 0x6a),
            },
        }
    }
}

/// Icon glyph preset mode.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IconMode {
    /// Glyphs that mostly need a Nerd Font in the terminal.
    #[default]
    Nerd,
    /// Symbols that need no patched font.
    Unicode,
    /// Short labels, such as `dir:`.
    Ascii,
    None,
}

/// Default icon strings for every built-in segment under a chosen [`IconMode`].
#[derive(Debug, Clone, Copy)]
pub struct IconSet {
    pub dir: &'static str,
    pub git: &'static str,
    pub tokens_in: &'static str,
    pub tokens_out: &'static str,
    pub model: &'static str,
    pub effort: &'static str,
    pub subagents: &'static str,
    pub background: &'static str,
    pub tasks: &'static str,
    pub quota: &'static str,
    pub cost: &'static str,
    pub session: &'static str,
    pub sandbox: &'static str,
    pub vim: &'static str,
    pub mode: &'static str,
    pub ttft: &'static str,
}

impl IconSet {
    /// The icons of `mode`, all empty for [`IconMode::None`].
    pub const fn for_mode(mode: IconMode) -> Self {
        match mode {
            IconMode::Nerd => Self {
                dir: "\u{f15b}",
                git: "\u{e0a0}",
                tokens_in: "\u{f062}",
                tokens_out: "\u{f063}",
                model: "\u{f525}",
                effort: "\u{f0e7}",
                subagents: "🤖",
                background: "\u{f085}",
                tasks: "\u{f013}",
                quota: "\u{f04c5}",
                cost: "$",
                session: "\u{f075}",
                sandbox: "\u{f0483}",
                vim: "\u{e62b}",
                mode: "\u{f058e}",
                ttft: "\u{f017}",
            },
            IconMode::Unicode => Self {
                dir: "▪",
                git: "⎇",
                tokens_in: "↑",
                tokens_out: "↓",
                model: "●",
                effort: "⚡",
                subagents: "🤖",
                background: "⟳",
                tasks: "⚙",
                quota: "◔",
                cost: "$",
                session: "▸",
                sandbox: "◈",
                vim: "V",
                mode: "◆",
                ttft: "⏱",
            },
            IconMode::Ascii => Self {
                dir: "dir:",
                git: "git:",
                tokens_in: "in:",
                tokens_out: "out:",
                model: "mdl:",
                effort: "eff:",
                subagents: "ag:",
                background: "bg:",
                tasks: "tsk:",
                quota: "q:",
                cost: "$",
                session: "ses:",
                sandbox: "sbx:",
                vim: "vim:",
                mode: "mode:",
                ttft: "ttft:",
            },
            IconMode::None => Self {
                dir: "",
                git: "",
                tokens_in: "",
                tokens_out: "",
                model: "",
                effort: "",
                subagents: "",
                background: "",
                tasks: "",
                quota: "",
                cost: "",
                session: "",
                sandbox: "",
                vim: "",
                mode: "",
                ttft: "",
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;

    fn env_from<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(key, _)| *key == k)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn no_color_and_dumb_term_disable_ansi_in_auto_mode() {
        assert_eq!(
            resolve_color_mode_with(ColorMode::Auto, env_from(&[("NO_COLOR", "1")])),
            ResolvedColorMode::None
        );
        assert_eq!(
            resolve_color_mode_with(ColorMode::Auto, env_from(&[("TERM", "dumb")])),
            ResolvedColorMode::None
        );
        assert_eq!(
            resolve_color_mode_with(ColorMode::Auto, env_from(&[("COLORTERM", "truecolor")])),
            ResolvedColorMode::TrueColor
        );
        assert_eq!(
            resolve_color_mode_with(ColorMode::Auto, env_from(&[("WT_SESSION", "guid")])),
            ResolvedColorMode::TrueColor
        );
        assert_eq!(
            resolve_color_mode_with(ColorMode::Auto, env_from(&[("TERM", "xterm-256color")])),
            ResolvedColorMode::Ansi256
        );
    }

    #[test]
    fn color_spec_parses_hex_ansi256_and_names() {
        let base = Palette::for_preset(ThemePreset::Tokyonight);
        assert_eq!(
            ColorSpec::Text("#7aa2f7".into()).resolve(&base).unwrap(),
            Color::rgb(0x7a, 0xa2, 0xf7)
        );
        assert_eq!(
            ColorSpec::Index(75).resolve(&base).unwrap(),
            Color::ansi256(75)
        );
        assert_eq!(
            ColorSpec::Text("ansi256:204".into())
                .resolve(&base)
                .unwrap(),
            Color::ansi256(204)
        );
        assert_eq!(
            ColorSpec::Text("blue".into()).resolve(&base).unwrap(),
            base.dir
        );
        assert!(ColorSpec::Text("#zzzzzz".into()).resolve(&base).is_err());
    }

    #[test]
    fn a_bad_color_is_refused_with_the_text_as_configured() {
        let base = Palette::for_preset(ThemePreset::Tokyonight);
        let error = |raw: &str| ColorSpec::Text(raw.into()).resolve(&base).unwrap_err();

        for raw in [
            "#",
            "#abc",
            "#7aa2f7ff",
            "#zzzzzz",
            "#+1+2+3",
            " #\u{e9}\u{e9}\u{e9} ",
        ] {
            assert_eq!(error(raw), ColorError::Hex { raw: raw.into() });
            assert_eq!(
                error(raw).to_string(),
                format!("invalid hex color '{raw}' (expected #rrggbb)")
            );
        }
        for raw in ["ansi256:256", "ansi256:-1", " ansi256: x ", "ansi256:"] {
            assert!(matches!(error(raw), ColorError::Ansi256Index { .. }));
            assert_eq!(
                error(raw).to_string(),
                format!("invalid ansi256 index in '{raw}'")
            );
        }
        for raw in ["256", " Teal ", ""] {
            assert_eq!(error(raw), ColorError::Unrecognized { raw: raw.into() });
            assert_eq!(
                error(raw).to_string(),
                format!(
                    "unrecognized color '{raw}' (expected #rrggbb, ansi256:N, 0..=255, or named color)"
                )
            );
        }
    }

    #[test]
    fn a_color_error_has_the_number_error_as_its_source() {
        let base = Palette::for_preset(ThemePreset::Tokyonight);
        let error = |raw: &str| ColorSpec::Text(raw.into()).resolve(&base).unwrap_err();

        assert_eq!(
            error("ansi256:256").source().unwrap().downcast_ref(),
            "256".parse::<u8>().as_ref().err()
        );
        assert!(error("#abc").source().is_none());
        assert!(error("teal").source().is_none());
    }

    const PRESETS: [ThemePreset; 5] = [
        ThemePreset::Tokyonight,
        ThemePreset::TokyonightStorm,
        ThemePreset::Classic,
        ThemePreset::CatppuccinMocha,
        ThemePreset::Nord,
    ];

    // No wildcard arm: a new preset fails to compile here until it is added to
    // PRESETS above.
    const _: () = match ThemePreset::Tokyonight {
        ThemePreset::Tokyonight
        | ThemePreset::TokyonightStorm
        | ThemePreset::Classic
        | ThemePreset::CatppuccinMocha
        | ThemePreset::Nord => (),
    };

    #[test]
    fn quota_warn_and_critical_match_context_gauge_backgrounds() {
        // build_quota pairs these with the context gauge's warn/critical text.
        for preset in PRESETS {
            let p = Palette::for_preset(preset);
            assert_eq!(p.quota_warn, p.context_warn_bg, "{preset:?}");
            assert_eq!(p.quota_critical, p.context_critical_bg, "{preset:?}");
        }
    }

    #[test]
    fn builtin_palettes_never_use_base16_reserved_indices() {
        for preset in PRESETS {
            let p = Palette::for_preset(preset);
            let colors = [
                p.dir,
                p.git,
                p.tokens_in,
                p.tokens_out,
                p.context_filled_bg,
                p.context_filled_fg,
                p.context_warn_bg,
                p.context_warn_fg,
                p.context_critical_bg,
                p.context_critical_fg,
                p.context_empty_bg,
                p.context_empty_fg,
                p.model,
                p.provider,
                p.effort,
                p.subagents,
                p.background,
                p.tasks,
                p.quota_ok,
                p.quota_warn,
                p.quota_critical,
                p.cost,
                p.session,
                p.sandbox,
                p.vim,
                p.mode,
                p.ttft,
                p.separator,
            ];
            for color in colors {
                if let Color::Ansi256(idx) = color {
                    assert!(!(16..=21).contains(&idx), "{preset:?} uses ansi256({idx})");
                }
            }
        }
    }

    #[test]
    fn rgb_to_ansi256_never_returns_base16_reserved_indices() {
        // Only red and green both nearest cube level 0 can reach 16..=21;
        // this sweeps both channels up to cube level 1.
        for r in 0..=95 {
            for g in 0..=95 {
                for b in 0..=255 {
                    let idx = rgb_to_ansi256(r, g, b);
                    assert!(
                        !(16..=21).contains(&idx),
                        "rgb({r},{g},{b}) quantizes to {idx}"
                    );
                }
            }
        }
    }

    #[test]
    fn rgb_to_ansi256_maps_black_white_and_primary_colors() {
        // Black takes the darkest gray, not cube slot 16.
        assert_eq!(rgb_to_ansi256(0, 0, 0), 232);
        assert_eq!(rgb_to_ansi256(255, 255, 255), 231);
        assert_eq!(rgb_to_ansi256(0x87, 0xaf, 0xff), 111);
        // Pure blue would be slot 21. Raising red (`#5f00ff`, 57) or green
        // (`#005fff`, 27) to level 1 is equally near, and ties raise red.
        assert_eq!(rgb_to_ansi256(0, 0, 255), 57);
        // Blue with a little green raises green rather than red.
        assert_eq!(rgb_to_ansi256(0, 40, 255), 27);
    }

    #[test]
    fn a_reset_color_is_drawn_as_the_default_in_every_color_mode() {
        let reset = Style {
            fg: Some(Color::Reset),
            bg: Some(Color::Reset),
            bold: false,
        };
        for mode in [
            ResolvedColorMode::TrueColor,
            ResolvedColorMode::Ansi256,
            ResolvedColorMode::None,
        ] {
            assert_eq!(reset.in_color_mode(mode), Style::default(), "{mode:?}");
        }
    }
}
