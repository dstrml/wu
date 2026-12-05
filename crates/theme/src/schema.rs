#![allow(missing_docs)]

use gpui::Hsla;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The appearance of a theme in serialized content.
#[derive(Debug, PartialEq, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceContent {
    Light,
    Dark,
}

/// Parses a color string into an [`Hsla`] value.
pub fn try_parse_color(color: &str) -> anyhow::Result<Hsla> {
    let gpui::Rgba { r, g, b, a } = gpui::Rgba::try_from(color)?;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let sum = max + min;
    let delta = max - min;
    if delta == 0.0 {
        return Ok(gpui::hsla(0., 0., sum / 2., a));
    }
    let (difference, sector) = if b > r.max(g) {
        (r - g, 4.)
    } else if r > g {
        (g - b, 0.)
    } else {
        (b - r, 2.)
    };
    let degrees = (difference / delta + sector) * 60.;
    let hue = degrees - (degrees / 360.).floor() * 360.;
    let saturation = delta / if sum > 1. { 2. - sum } else { sum };
    Ok(gpui::hsla(hue / 360., saturation, sum / 2., a))
}
