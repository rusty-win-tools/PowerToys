//! Opaque sRGB and CSS colors for the native mixer.
use anyhow::{Context, Result};
use serde_json::{Value, json};

type Rgb = [u8; 3];

pub fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn parse(value: &str) -> Option<Rgb> {
    let input = value.trim().to_ascii_lowercase();
    let args = |prefix: &str| {
        let mut parts = input
            .strip_prefix(prefix)?
            .strip_suffix(')')?
            .split(',')
            .map(str::trim);
        let values = [parts.next()?, parts.next()?, parts.next()?];
        parts.next().is_none().then_some(values)
    };
    if let Some([r, g, b]) = args("rgb(") {
        return Some([r.parse().ok()?, g.parse().ok()?, b.parse().ok()?]);
    }
    if let Some([h, s, l]) = args("hsl(") {
        let percent = |s: &str| {
            let n: f64 = s.strip_suffix('%')?.parse().ok()?;
            (0.0..=100.0).contains(&n).then_some(n / 100.0)
        };
        let hue: f64 = h.strip_suffix("deg").unwrap_or(h).parse().ok()?;
        if !hue.is_finite() {
            return None;
        }
        let light = percent(l)?;
        let amplitude = percent(s)? * light.min(1.0 - light);
        return Some([0., 8., 4.].map(|offset| {
            let k = (offset + hue.rem_euclid(360.) / 30.) % 12.;
            let channel = light - amplitude * (k - 3.).min(9. - k).clamp(-1., 1.);
            (channel * 255.).round() as u8
        }));
    }
    let digits = input.strip_prefix('#').unwrap_or(&input);
    if !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        3 => Some([8, 4, 0].map(|shift| ((n >> shift) & 15) as u8 * 17)),
        6 => Some([16, 8, 0].map(|shift| (n >> shift) as u8)),
        _ => None,
    }
}

fn hsl(rgb: Rgb) -> String {
    let [r, g, b] = rgb.map(|c| f64::from(c) / 255.);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let span = max - min;
    let l = (max + min) / 2.;
    let (h, s) = if span == 0. {
        (0., 0.)
    } else {
        let sector = if max == r {
            (g - b) / span
        } else if max == g {
            2. + (b - r) / span
        } else {
            4. + (r - g) / span
        };
        (
            sector.rem_euclid(6.) * 60.,
            span / (1. - (2. * l - 1.).abs()),
        )
    };
    format!("hsl({h:.2}, {:.2}%, {:.2}%)", s * 100., l * 100.)
}

fn luminance(rgb: Rgb) -> f64 {
    let [r, g, b] = rgb.map(|channel| {
        let v = f64::from(channel) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn formats(color: Rgb) -> Value {
    let [r, g, b] = color;
    json!({
        "channels": color,
        "hex": hex(color),
        "rgb": format!("rgb({r}, {g}, {b})"),
        "hsl": hsl(color)
    })
}

pub fn compare(ink: &str, paper: &str) -> Result<Value> {
    let ink = parse(ink).context("Check Ink. Enter #RGB, #RRGGBB, rgb(…) or hsl(…).")?;
    let paper = parse(paper).context("Check Paper. Enter #RGB, #RRGGBB, rgb(…) or hsl(…).")?;
    let a = luminance(ink);
    let b = luminance(paper);
    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
    Ok(json!({
        "ink": formats(ink),
        "paper": formats(paper),
        "ratio": format!("{ratio:.2}:1"),
        "normal": ratio >= 4.5,
        "large": ratio >= 3.0,
        "enhanced": ratio >= 7.0
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_contrast_without_rounding_and_round_trips_hsl() {
        let result = compare("hsl(-120deg,100%,50%)", "rgb(255, 255, 255)").unwrap();
        assert_eq!(result["ink"]["hex"], "#0000FF");
        assert_eq!(result["enhanced"], true);
        assert_eq!(compare("#000", "#fff").unwrap()["ratio"], "21.00:1");
        assert_eq!(compare("#777", "#FFF").unwrap()["normal"], false);
        assert_eq!(parse(&hsl([54, 120, 239])), Some([54, 120, 239]));
    }

    #[test]
    fn rejects_alpha_invalid_channels_and_nonfinite_hues() {
        for input in [
            "#fff1",
            "rgb(0,1,256)",
            "hsl(NaN,50%,30%)",
            "#ＡＢＣ",
            "rgb(1,2,3,4)",
        ] {
            assert!(parse(input).is_none());
        }
    }
}
