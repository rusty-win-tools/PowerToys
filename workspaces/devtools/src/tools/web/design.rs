use super::*;
use csscolorparser::Color;
use qrcode::{EcLevel, QrCode};

pub fn qr(r: &Request) -> Done {
    let scale = r.count(1, "Pixels per module", 1, 12)?;
    limit(
        r.text.len(),
        2900,
        "QR input exceeds 2,900 bytes. Shorten the text.",
    )?;
    let correction = match r.arg(0).chars().next() {
        Some('H') => EcLevel::H,
        Some('Q') => EcLevel::Q,
        Some('L') => EcLevel::L,
        _ => EcLevel::M,
    };
    let code = QrCode::with_error_correction_level(r.bytes(), correction)
        .map_err(|e| format!("QR: {e}. Shorten the text or lower error correction."))?;
    let size = code.width() + 8;
    let pixels = size * scale;
    let mut dark = vec![false; size * size];
    let mut path = String::new();
    for y in 4..size - 4 {
        for x in 4..size - 4 {
            if code[(x - 4, y - 4)] == qrcode::Color::Dark {
                dark[y * size + x] = true;
                let _ = write!(path, "M{x} {y}h1v1h-1z");
            }
        }
    }
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" width="{pixels}" height="{pixels}" shape-rendering="crispEdges"><rect width="100%" height="100%" fill="white"/><path d="{path}" fill="black"/></svg>"#
    );
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, pixels as u32, pixels as u32);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| format!("PNG: {e}"))?;
        let mut raster = Vec::with_capacity(pixels * pixels);
        for row in dark.chunks(size) {
            r.check()?;
            for _ in 0..scale {
                for &cell in row {
                    raster.extend(std::iter::repeat_n(if cell { 0 } else { 255 }, scale));
                }
            }
        }
        writer
            .write_image_data(&raster)
            .map_err(|e| format!("PNG: {e}"))?;
        writer.finish().map_err(|e| format!("PNG: {e}"))?;
    }
    let mut output = Output::new(svg, "svg").preview(Preview::Qr { size, dark });
    output.png = Some(bytes.into());
    Ok(output)
}

fn parse(s: &str) -> Result<[u8; 4], String> {
    limit(s.len(), 160, "Use a CSS color shorter than 160 bytes.")?;
    let color = s
        .trim()
        .parse::<Color>()
        .map_err(|_| "Use a CSS color, e.g. #3274BA or rgb(50,116,186).")?;
    if ![color.r, color.g, color.b, color.a]
        .iter()
        .all(|c| c.is_finite())
    {
        return Err("Color channels must be finite.".into());
    }
    Ok(color.to_rgba8())
}

fn colors(r: &Request) -> Result<Vec<[u8; 4]>, String> {
    let mut colors = Vec::new();
    for (i, line) in r
        .text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        colors.push(parse(line).map_err(|e| format!("Color {}: {e}", i + 1))?);
        limit(colors.len(), 16, "Enter no more than 16 colors.")?;
    }
    if colors.is_empty() {
        return Err("Enter at least one CSS color.".into());
    }
    Ok(colors)
}

fn hex([r, g, b, a]: [u8; 4]) -> String {
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

fn opaque(s: &str) -> Result<[u8; 4], String> {
    let c = parse(s)?;
    if c[3] != 255 {
        return Err("Use an opaque color here.".into());
    }
    Ok(c)
}

pub fn placeholder(r: &Request) -> Done {
    let w = r.count(0, "Width", 16, 8192)? as u32;
    let h = r.count(1, "Height", 16, 8192)? as u32;
    let bg = opaque(r.arg(2)).map_err(|e| format!("Background: {e}"))?;
    let fg = opaque(r.arg(3)).map_err(|e| format!("Text: {e}"))?;
    let label = r.text.trim();
    if label.is_empty()
        || label
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}'))
    {
        return Err("Enter one line of label text without control characters.".into());
    }
    limit(
        label.chars().count(),
        120,
        "Use up to 120 characters for the label.",
    )?;
    let font_size = label_size(w as f32, h as f32, label);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
  <rect width="100%" height="100%" fill="{}"/>
  <text x="50%" y="50%" dominant-baseline="central" text-anchor="middle" font-family="sans-serif" font-size="{font_size:.2}" fill="{}">{}</text>
</svg>"#,
        hex(bg),
        hex(fg),
        html_escape::encode_text(label)
    );
    Ok(Output::new(svg, "svg").preview(Preview::Placeholder {
        size: [w, h],
        fg,
        bg,
        label: label.into(),
        font_size,
    }))
}

fn label_size(width: f32, height: f32, label: &str) -> f32 {
    (height * 0.18).min(width * 1.25 / label.chars().count().max(1) as f32)
}

fn hsl([red, green, blue, _]: [u8; 4]) -> (f64, f64, f64) {
    let [r, g, b] = [red, green, blue].map(|channel| f64::from(channel) / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let delta = max - min;
    let lightness = (max + min) / 2.;
    if delta == 0. {
        return (0., 0., lightness);
    }
    let hue = if max == r {
        ((g - b) / delta).rem_euclid(6.)
    } else if max == g {
        (b - r) / delta + 2.
    } else {
        (r - g) / delta + 4.
    };
    (
        hue * 60.,
        delta / (1. - (2. * lightness - 1.).abs()),
        lightness,
    )
}

pub fn color(r: &Request) -> Done {
    let colors = colors(r)?;
    let mut out = String::new();
    for &c @ [red, green, blue, alpha] in &colors {
        let (h, s, l) = hsl(c);
        let a = math::fmt(alpha as f64 / 255.);
        let _ = writeln!(
            out,
            "{}\nrgb({red} {green} {blue} / {a})\nhsl({h:.2} {:.2}% {:.2}% / {a})\n",
            hex(c),
            s * 100.,
            l * 100.
        );
    }
    Ok(Output::new(out, "txt").preview(Preview::Colors(colors)))
}

fn luminance(c: [f64; 3]) -> f64 {
    let [r, g, b] = c.map(|x| {
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    });
    r * 0.2126 + g * 0.7152 + b * 0.0722
}

pub fn contrast(r: &Request) -> Done {
    let fg = parse(&r.text)?;
    let bg = opaque(r.arg(0))?;
    let alpha = fg[3] as f64 / 255.;
    let background = [0, 1, 2].map(|i| bg[i] as f64 / 255.);
    let foreground =
        [0, 1, 2].map(|i| (fg[i] as f64 / 255.) * alpha + background[i] * (1. - alpha));
    let (a, b) = (luminance(foreground), luminance(background));
    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
    let meets = |n| if ratio >= n { "Pass" } else { "Fail" };
    let out = format!(
        "{ratio:.3}:1   ·   {} on {}\n\nNormal text\n  AA   4.5:1   {}\n  AAA  7.0:1   {}\n\nLarge text\n  AA   3.0:1   {}\n  AAA  4.5:1   {}\n\nLarge: 18 pt or 14 pt bold and up.",
        hex(fg),
        hex(bg),
        meets(4.5),
        meets(7.),
        meets(3.),
        meets(4.5)
    );
    let visible = [0, 1, 2, 3].map(|i| {
        if i == 3 {
            255
        } else {
            (foreground[i] * 255.).round() as u8
        }
    });
    Ok(Output::new(out, "txt").preview(Preview::Contrast { fg: visible, bg }))
}

pub fn palette(r: &Request) -> Done {
    let base = opaque(&r.text)?;
    let count = r.count(0, "Steps", 1, 8)? as i32;
    let mut colors = Vec::new();
    let mut out = ":root {\n".to_owned();
    for step in -count..=count {
        let fraction = step.abs() as f64 / (count + 1) as f64;
        let target = if step < 0 { 255. } else { 0. };
        let mut c = base;
        for channel in &mut c[..3] {
            *channel = (*channel as f64 * (1. - fraction) + target * fraction).round() as u8;
        }
        colors.push(c);
        let _ = writeln!(out, "  --tone-{}: {};", step + count + 1, hex(c));
    }
    out.push('}');
    Ok(Output::new(out, "css").preview(Preview::Colors(colors)))
}

pub fn gradient(r: &Request) -> Done {
    let colors = colors(r)?;
    if colors.len() < 2 {
        return Err("Enter at least two colors, one per line.".into());
    }
    let stops = colors
        .iter()
        .enumerate()
        .map(|(i, c)| {
            format!(
                "{} {:.2}%",
                hex(*c),
                i as f64 * 100. / (colors.len() - 1) as f64
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let degrees = if r.arg(0) == "Linear" {
        Some(number(r.arg(1), "Angle")?.rem_euclid(360.))
    } else {
        None
    };
    let css = if let Some(angle) = degrees {
        format!(
            "background: linear-gradient({}deg, {stops});",
            math::fmt(angle)
        )
    } else {
        format!("background: radial-gradient(circle, {stops});")
    };
    Ok(Output::new(css, "css").preview(Preview::Gradient {
        colors,
        degrees: degrees.map(|n| n as f32),
    }))
}

fn pixels(s: &str, name: &str, min: f64) -> Result<f64, String> {
    let n = number(s, name)?;
    if !(min..=100_000.).contains(&n) {
        return Err(format!("{name} must be between {min} and 100000 px."));
    }
    Ok(n)
}

pub fn shadow(r: &Request) -> Done {
    let color = parse(&r.text)?;
    let x = pixels(r.arg(0), "X", -100_000.)?;
    let y = pixels(r.arg(1), "Y", -100_000.)?;
    let blur = pixels(r.arg(2), "Blur", 0.)?;
    let spread = pixels(r.arg(3), "Spread", -100_000.)?;
    let inset = if r.on(4) { "inset " } else { "" };
    Ok(Output::new(
        format!(
            "box-shadow: {inset}{x}px {y}px {blur}px {spread}px {};",
            hex(color)
        ),
        "css",
    )
    .preview(Preview::Colors(vec![color])))
}

pub fn clamp(r: &Request) -> Done {
    let parts: Vec<_> = r.text.split_whitespace().collect();
    let [min, max] = parts.as_slice() else {
        return Err("Enter two font sizes in pixels: 16 32".into());
    };
    let (low, high) = (
        pixels(min, "Minimum size", 0.1)?,
        pixels(max, "Maximum size", 0.1)?,
    );
    let (left, right) = (
        pixels(r.arg(0), "Minimum width", 1.)?,
        pixels(r.arg(1), "Maximum width", 1.)?,
    );
    let root = pixels(r.arg(2), "Root font size", 0.1)?;
    if left >= right || low >= high {
        return Err("Each maximum must be larger than the corresponding minimum.".into());
    }
    let slope = (high - low) / (right - left);
    let intercept = (low - left * slope) / root;
    let css = format!(
        "font-size: clamp({}rem, {}rem + {}vw, {}rem);",
        math::fmt(low / root),
        math::fmt(intercept),
        math::fmt(slope * 100.),
        math::fmt(high / root)
    );
    Ok(Output::new(css, "css"))
}

pub fn length(r: &Request) -> Done {
    let value = pixels(&r.text, "Length", -100_000.)?;
    let root = pixels(r.arg(1), "Root font size", 0.1)?;
    let parent = pixels(r.arg(2), "Parent font size", 0.1)?;
    let viewport = pixels(r.arg(3), "Viewport width", 1.)?;
    let units = [
        ("px", 1.),
        ("rem", root),
        ("em", parent),
        ("pt", 96. / 72.),
        ("vw", viewport / 100.),
    ];
    let input = units.iter().find(|(s, _)| *s == r.arg(0)).unwrap().1;
    plain(
        units
            .iter()
            .map(|(name, factor)| format!("{}{name}", math::fmt(value * input / factor)))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_export_has_white_border_and_matching_png_size() {
        let (tool, r) = sample("qr");
        let result = tool.run(&r).unwrap();
        let Some(Preview::Qr { size, dark }) = result.preview else {
            panic!()
        };
        assert!(!dark[..size * 4].contains(&true));
        assert!(dark[size * 4 + 4]);
        let png = result.png.unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let reader = decoder.read_info().unwrap();
        assert_eq!(reader.info().width as usize, size * 6);
    }

    #[test]
    fn contrast_and_svg_escaping() {
        let (tool, mut r) = sample("contrast");
        r.text = "black".into();
        assert!(tool.run(&r).unwrap().text.contains("21.000:1"));
        r.text = "transparent".into();
        assert!(tool.run(&r).unwrap().text.contains("1.000:1"));
        let (tool, mut r) = sample("placeholder");
        r.text = "A & B <title>".into();
        let svg = tool.run(&r).unwrap().text;
        let doc = roxmltree::Document::parse(&svg).unwrap();
        assert_eq!(
            doc.root_element().last_element_child().unwrap().text(),
            Some(r.text.as_str())
        );
    }
}
