use gpui::{Hsla, Rgba};

/// A color in the OKLab perceptual color space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklab {
    /// Perceptual lightness, in `0.0..=1.0`.
    pub l: f32,
    /// Green/red opponent axis.
    pub a: f32,
    /// Blue/yellow opponent axis.
    pub b: f32,
}

/// A color in the OKLCh perceptual color space (the cylindrical form of OKLab).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklch {
    /// Perceptual lightness, in `0.0..=1.0`.
    pub l: f32,
    /// Chroma (colorfulness).
    pub chroma: f32,
    /// Hue, in degrees (`0.0..360.0`).
    pub hue: f32,
}

/// Converts an sRGB color to OKLab.
pub fn hsla_to_oklab(color: Hsla) -> Oklab {
    let rgba = Rgba::from(color);
    let [r, g, b] = [rgba.r, rgba.g, rgba.b].map(|channel| {
        if channel <= 0.04045 {
            channel * (1.0 / 12.92)
        } else {
            channel
                .mul_add((1.0_f64 / 1.055) as f32, (0.055_f64 / 1.055) as f32)
                .powf(2.4)
        }
    });
    let l = (0.41222146 * r + 0.53633255 * g + 0.051445995 * b).cbrt();
    let m = (0.2119035 * r + 0.6806995 * g + 0.10739696 * b).cbrt();
    let s = (0.08830246 * r + 0.28171885 * g + 0.6299787 * b).cbrt();
    Oklab {
        l: (0.21045426 * l + 0.7936178 * m - 0.004072047 * s).clamp(0., 1.),
        a: 1.9779985 * l - 2.4285922 * m + 0.4505937 * s,
        b: 0.025904037 * l + 0.78277177 * m - 0.80867577 * s,
    }
}

/// Converts an sRGB color to polar OKLab coordinates.
pub fn hsla_to_oklch(color: Hsla) -> Oklch {
    let Oklab { l, a, b } = hsla_to_oklab(color);
    let angle = (std::f32::consts::PI + (-b).atan2(-a)).to_degrees();
    Oklch {
        l,
        chroma: a.hypot(b),
        hue: angle - (angle / 360.).floor() * 360.,
    }
}

/// Converts polar OKLab to sRGB and clips channels outside the sRGB gamut.
pub fn oklch_to_hsla(color: Oklch, alpha: f32) -> Hsla {
    let (sin, cos) = color.hue.to_radians().sin_cos();
    let a = cos * color.chroma.max(0.);
    let b = sin * color.chroma.max(0.);
    let [l, m, s] = [
        color.l + 0.39633778 * a + 0.21580376 * b,
        color.l - 0.105561346 * a - 0.06385417 * b,
        color.l - 0.08948418 * a - 1.2914855 * b,
    ]
    .map(|value| value * value * value);
    let [r, g, b] = [
        4.0767417 * l - 3.3077116 * m + 0.23096994 * s,
        -1.268438 * l + 2.6097574 * m - 0.34131938 * s,
        -0.0041960864 * l - 0.7034186 * m + 1.7076147 * s,
    ]
    .map(|channel| {
        let linear = channel.clamp(0., 1.);
        if linear <= 0.0031308 {
            12.92 * linear
        } else {
            linear.powf(1.0 / 2.4) * 1.055 - 0.055
        }
    });
    Hsla::from(Rgba { r, g, b, a: alpha })
}

#[cfg(test)]
mod tests {
    use super::*;
    use palette::{FromColor, LinSrgba, OklabHue, Srgba};

    #[test]
    fn color_conversions_match_palette() -> anyhow::Result<()> {
        for index in 0..4096u32 {
            let bits = index.wrapping_mul(2_654_435_761);
            let rgba = gpui::rgba(bits);
            let parsed = palette::Hsla::from_color(Srgba::new(rgba.r, rgba.g, rgba.b, rgba.a));
            let color = crate::try_parse_color(&format!("#{bits:08x}"))?;
            assert_eq!(
                color,
                gpui::hsla(
                    parsed.hue.into_positive_degrees() / 360.,
                    parsed.saturation,
                    parsed.lightness,
                    parsed.alpha
                )
            );

            let rgba = Rgba::from(color);
            let linear: LinSrgba = Srgba::new(rgba.r, rgba.g, rgba.b, rgba.a).into_linear();
            let lab = palette::Oklab::from_color(linear);
            let lch = palette::Oklch::from_color(linear);
            assert_eq!(
                hsla_to_oklab(color),
                Oklab {
                    l: lab.l,
                    a: lab.a,
                    b: lab.b
                }
            );
            assert_eq!(
                hsla_to_oklch(color),
                Oklch {
                    l: lch.l,
                    chroma: lch.chroma,
                    hue: lch.hue.into_positive_degrees()
                }
            );

            let sample = Oklch {
                l: color.l * 1.5 - 0.1,
                chroma: color.s - 0.2,
                hue: color.h * 1080. - 360.,
            };
            let reference =
                palette::Oklch::new(sample.l, sample.chroma, OklabHue::from_degrees(sample.hue));
            let (r, g, b, _) =
                Srgba::from_linear(LinSrgba::from_color(reference)).into_components();
            assert_eq!(
                oklch_to_hsla(sample, color.a),
                Hsla::from(Rgba {
                    r,
                    g,
                    b,
                    a: color.a
                })
            );
        }
        Ok(())
    }
}
