//! The `[palette]` table and how its colors resolve over the theme's.

use serde::{
    Deserialize,
    Serialize,
};

use super::{
    Config,
    ConfigColorError,
};
use crate::theme::{
    Color,
    ColorSpec,
    Palette,
};

impl Config {
    /// Build the concrete [`Palette`] by layering `[palette]` overrides on top
    /// of `self.theme`.
    ///
    /// # Errors
    ///
    /// If a `[palette]` color does not resolve: the first one, with its key.
    pub fn resolve_palette(&self) -> Result<Palette, ConfigColorError> {
        let base = Palette::for_preset(self.theme);
        let mut p = base;
        let apply = |slot: &mut Color, spec: &Option<ColorSpec>, key: &str| {
            if let Some(c) = spec {
                *slot = c.resolve(&base).map_err(|err| ConfigColorError {
                    key: key.to_string(),
                    err,
                })?;
            }
            Ok(())
        };

        apply(
            &mut p.separator,
            &self.palette.separator_fg,
            "palette.separator_fg",
        )?;
        apply(
            &mut p.provider,
            &self.palette.provider_fg,
            "palette.provider_fg",
        )?;
        apply(&mut p.dir, &self.palette.dir_fg, "palette.dir_fg")?;
        apply(&mut p.git, &self.palette.git_fg, "palette.git_fg")?;
        apply(
            &mut p.tokens_in,
            &self.palette.tokens_in_fg,
            "palette.tokens_in_fg",
        )?;
        apply(
            &mut p.tokens_out,
            &self.palette.tokens_out_fg,
            "palette.tokens_out_fg",
        )?;
        apply(&mut p.model, &self.palette.model_fg, "palette.model_fg")?;
        apply(&mut p.effort, &self.palette.effort_fg, "palette.effort_fg")?;
        apply(
            &mut p.subagents,
            &self.palette.subagents_fg,
            "palette.subagents_fg",
        )?;
        apply(
            &mut p.background,
            &self.palette.background_fg,
            "palette.background_fg",
        )?;
        apply(&mut p.tasks, &self.palette.tasks_fg, "palette.tasks_fg")?;
        apply(&mut p.quota_ok, &self.palette.quota_fg, "palette.quota_fg")?;
        apply(&mut p.cost, &self.palette.cost_fg, "palette.cost_fg")?;
        apply(
            &mut p.session,
            &self.palette.session_fg,
            "palette.session_fg",
        )?;
        apply(
            &mut p.sandbox,
            &self.palette.sandbox_fg,
            "palette.sandbox_fg",
        )?;
        apply(&mut p.vim, &self.palette.vim_fg, "palette.vim_fg")?;
        apply(&mut p.mode, &self.palette.mode_fg, "palette.mode_fg")?;
        apply(&mut p.ttft, &self.palette.ttft_fg, "palette.ttft_fg")?;
        Ok(p)
    }
}

/// Resolve an optional color override against `default` and `palette`.
///
/// A color that does not resolve gives `default` too, since a render has
/// nowhere to report it. Loading a config and [`Config::apply_value`] refuse or
/// drop such a color, so only a config built without them, or changed since,
/// can hold one.
pub fn resolve_color(spec: &Option<ColorSpec>, default: Color, palette: &Palette) -> Color {
    spec.as_ref()
        .and_then(|s| s.resolve(palette).ok())
        .unwrap_or(default)
}

/// Colors that replace the theme's (`[palette]`); `None` keeps the theme's. A
/// named color such as `blue` stands for the theme's own, not for an override
/// here.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PaletteOverrides {
    pub separator_fg: Option<ColorSpec>,
    pub provider_fg: Option<ColorSpec>,
    pub dir_fg: Option<ColorSpec>,
    pub git_fg: Option<ColorSpec>,
    pub tokens_in_fg: Option<ColorSpec>,
    pub tokens_out_fg: Option<ColorSpec>,
    pub model_fg: Option<ColorSpec>,
    pub effort_fg: Option<ColorSpec>,
    pub subagents_fg: Option<ColorSpec>,
    pub background_fg: Option<ColorSpec>,
    pub tasks_fg: Option<ColorSpec>,
    /// Replaces [`Palette::quota_ok`] alone: the warn and critical colors stay
    /// the theme's.
    pub quota_fg: Option<ColorSpec>,
    pub cost_fg: Option<ColorSpec>,
    pub session_fg: Option<ColorSpec>,
    pub sandbox_fg: Option<ColorSpec>,
    pub vim_fg: Option<ColorSpec>,
    pub mode_fg: Option<ColorSpec>,
    pub ttft_fg: Option<ColorSpec>,
}
