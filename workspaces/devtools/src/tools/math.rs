mod expression;

use super::*;
use std::fmt::Write;

const STORAGE: &[&str] = &[
    "MiB", "B", "kB", "MB", "GB", "TB", "KiB", "GiB", "TiB", "bit", "kbit", "Mbit", "Gbit",
];
const RATE: &[&str] = &[
    "Mbit/s", "kbit/s", "Gbit/s", "MB/s", "MiB/s", "KiB/s", "B/s",
];
const UNITS: &[(&[&str], &[f64])] = &[
    (
        &["m", "mm", "cm", "km", "in", "ft", "yd", "mi", "nmi"],
        &[
            1., 0.001, 0.01, 1000., 0.0254, 0.3048, 0.9144, 1609.344, 1852.,
        ],
    ),
    (
        &["m²", "cm²", "km²", "ft²", "acre", "ha"],
        &[1., 0.0001, 1e6, 0.09290304, 4046.8564224, 1e4],
    ),
    (
        &["L", "mL", "m³", "US gal", "US qt", "US fl oz", "Imp gal"],
        &[
            1.,
            0.001,
            1000.,
            3.785411784,
            0.946352946,
            0.0295735295625,
            4.54609,
        ],
    ),
    (
        &["kg", "g", "mg", "t", "lb", "oz", "st"],
        &[
            1.,
            0.001,
            1e-6,
            1000.,
            0.45359237,
            0.028349523125,
            6.35029318,
        ],
    ),
    (
        &["m/s", "km/h", "mph", "kn"],
        &[1., 1. / 3.6, 0.44704, 1852. / 3600.],
    ),
    (
        &["Pa", "kPa", "bar", "atm", "psi"],
        &[1., 1000., 1e5, 101325., 6894.757293168],
    ),
    (
        &["J", "kJ", "Wh", "kWh", "kcal"],
        &[1., 1000., 3600., 3.6e6, 4184.],
    ),
    (
        &["deg", "rad", "turn"],
        &[1., 180. / std::f64::consts::PI, 360.],
    ),
    (
        &["s", "ns", "µs", "ms", "min", "h", "d", "wk"],
        &[1., 1e-9, 1e-6, 1e-3, 60., 3600., 86400., 604800.],
    ),
];

pub const TOOLS: &[Tool] = &[
    Tool::new("calculator", "Expression calculator", "Use + − * / % ^, parentheses, pi, e, sin, cos, tan, sqrt, abs, log, ln, min or max. One expression per line.", "safe math arithmetic evaluate radians", "2^3 + sqrt(81)\nmax(1, 2.5) * pi\nsin(pi / 2)", expression::calculate)
        .options(&[Choice("Angles", &["Radians", "Degrees"])]),
    Tool::new("base", "Number bases", "Convert signed 128-bit integers. Auto detects 0x, 0b and 0o, otherwise decimal. One per line.", "radix decimal binary hexadecimal octal", "0xFF\n-42\n0b1101", base)
        .options(&[Value("From (2–36)", "auto"), Value("To (2–36)", "16"), Flag("Show common bases", true)]),
    Tool::new("roman", "Roman numerals", "Convert decimal values from 1 to 3999 or canonical Roman numerals, one per line.", "integer roman converter", "1994\nMMXXVI", roman),
    Tool::new("percent", "Percentages", "Enter A, then set B. Change measures from A to B; discount subtracts B percent from A.", "percent off difference increase growth tax discount", "240", percent)
        .options(&[Choice("Calculate", &["B% of A", "A as % of B", "Change A to B", "Add B%", "Discount B%"]), Value("B", "15")]),
    Tool::new("summary", "Number statistics", "Separate finite numbers by commas or whitespace. Includes mean, median and standard deviation.", "average sum range minimum maximum variance", "12, 18, 21, 23.5, 30", summary)
        .options(&[Choice("Deviation", &["Population", "Sample"])]),
    Tool::new("fraction", "Fraction calculator", "Enter A as a signed fraction or integer. Use B for arithmetic. Components up to 15 digits.", "rational simplify gcd reduce arithmetic", "7/12", fraction)
        .options(&[Choice("Operation", &["Simplify A", "A + B", "A − B", "A × B", "A ÷ B"]), Value("B", "1/6")]),
    Tool::new("bits", "Bit inspector", "Inspect an unsigned integer (decimal, 0x, 0b or 0o) at a fixed width. Bit zero is the least significant.", "mask bits flags byte endian signed two complement", "0xA41F", bits)
        .options(&[Choice("Width", &["16", "8", "32", "64"])]),
    Tool::new("units", "Unit converter", "Enter a number and select its unit. See all compatible units for that measurement.", "length distance weight volume area speed pressure angle mass time energy metric imperial", "12.5", units)
        .options(&[Choice("From", &["m", "mm", "cm", "km", "in", "ft", "yd", "mi", "nmi", "m²", "cm²", "km²", "ft²", "acre", "ha", "L", "mL", "m³", "US gal", "US qt", "US fl oz", "Imp gal", "kg", "g", "mg", "t", "lb", "oz", "st", "m/s", "km/h", "mph", "kn", "Pa", "kPa", "bar", "atm", "psi", "J", "kJ", "Wh", "kWh", "kcal", "deg", "rad", "turn", "s", "ns", "µs", "ms", "min", "h", "d", "wk"])]),
    Tool::new("temperature", "Temperature", "Convert a temperature to Celsius, Fahrenheit, Kelvin and Rankine. Values below absolute zero are rejected.", "degrees celsius fahrenheit kelvin", "21.5", temperature)
        .options(&[Choice("From", &["°C", "°F", "K", "°R"])]),
    Tool::new("storage", "Data sizes", "Compare storage units. kB = 1,000 bytes; KiB = 1,024 bytes; 8 bits = 1 byte.", "binary decimal file bytes kb kib mb mib gb gib", "512", storage)
        .options(&[Choice("From", STORAGE)]),
    Tool::new("transfer", "Transfer ETA", "Enter total data size, link speed and optional usable bandwidth percentage. No network is accessed.", "download upload time bandwidth rate speed estimate", "720", transfer)
        .options(&[Choice("Size", STORAGE), Value("Rate", "50"), Choice("Unit", RATE), Value("Usable %", "90")]),
    Tool::new("ratio", "Aspect ratio", "Enter width × height, like 1920x1080. Compute a proportional size and reduced aspect ratio.", "resolution resize scale pixels video", "1920x1080", ratio)
        .options(&[Choice("Fix", &["Width", "Height"]), Value("Pixels", "800")]),
    Tool::new("ppi", "Screen density", "Enter a resolution like 2560x1440, plus the physical diagonal in inches. Assumes square pixels.", "dpi ppi pixels monitor diagonal pitch", "2560x1440", density)
        .options(&[Value("Diagonal (in)", "27")]),
    Tool::new("sequence", "Number sequence", "Generate a stepped integer list from a starting value. Negative steps count down.", "range series increment generate", "100", sequence)
        .options(&[Value("Step", "5"), Value("Count", "10"), Choice("Separate", &["Lines", "Comma", "Space"])]),
];

pub(super) fn fmt(n: f64) -> String {
    if n == 0. {
        return "0".into();
    }
    if !(1e-8..1e13).contains(&n.abs()) {
        return format!("{n:.10e}");
    }
    let precision = (11. - n.abs().log10().floor()).clamp(0., 19.) as usize;
    let s = format!("{n:.precision$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').into()
    } else {
        s
    }
}

fn finite(n: f64) -> Result<f64, String> {
    if n.is_finite() {
        Ok(n)
    } else {
        Err("Result is out of range. Use smaller values.".into())
    }
}

fn positive(s: &str, name: &str) -> Result<f64, String> {
    let n = number(s, name)?;
    if n <= 0. {
        Err(format!("{name} must be greater than zero."))
    } else {
        Ok(n)
    }
}

fn natural(s: &str, name: &str) -> Result<f64, String> {
    let n = number(s, name)?;
    if n < 0. {
        Err(format!("{name} cannot be negative."))
    } else {
        Ok(n)
    }
}

fn int(s: &str, from: Option<u32>) -> Result<i128, String> {
    let sign = s.starts_with('-');
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (radix, digits) = match from {
        Some(radix) => (radix, digits),
        None if digits.starts_with("0x") || digits.starts_with("0X") => (16, &digits[2..]),
        None if digits.starts_with("0b") || digits.starts_with("0B") => (2, &digits[2..]),
        None if digits.starts_with("0o") || digits.starts_with("0O") => (8, &digits[2..]),
        None => (10, digits),
    };
    if digits.starts_with(['+', '-']) {
        return Err("Unexpected sign in number.".into());
    }
    let signed = if sign {
        format!("-{digits}")
    } else {
        digits.to_owned()
    };
    i128::from_str_radix(&signed, radix)
        .map_err(|e| format!("Base {radix}: {e}. Check digits and signed 128-bit bounds."))
}

fn in_base(n: i128, radix: u32) -> String {
    let mut magnitude = n.unsigned_abs();
    let mut chars = Vec::new();
    loop {
        let digit = (magnitude % radix as u128) as u32;
        chars.push(char::from_digit(digit, radix).unwrap().to_ascii_uppercase());
        magnitude /= radix as u128;
        if magnitude == 0 {
            break;
        }
    }
    if n.is_negative() {
        chars.push('-');
    }
    chars.into_iter().rev().collect()
}

fn base(r: &Request) -> Done {
    let from = if r.arg(0).trim().eq_ignore_ascii_case("auto") {
        None
    } else {
        Some(r.count(0, "From", 2, 36)? as u32)
    };
    let to = r.count(1, "To", 2, 36)? as u32;
    let mut out = String::new();
    for (i, line) in r.text.lines().enumerate() {
        let n = int(line.trim(), from).map_err(|e| format!("Line {}: {e}", i + 1))?;
        if r.on(2) {
            if i > 0 {
                append(&mut out, "\n")?;
            }
            let mut radices = vec![2, 8, 10, 16];
            if !radices.contains(&to) {
                radices.push(to);
            }
            for radix in radices {
                append(
                    &mut out,
                    &format!("Base {radix:>2}  {}\n", in_base(n, radix)),
                )?;
            }
        } else {
            if i > 0 {
                append(&mut out, "\n")?;
            }
            append(&mut out, &in_base(n, to))?;
        }
    }
    plain(out)
}

const ROMAN: &[(usize, &str)] = &[
    (1000, "M"),
    (900, "CM"),
    (500, "D"),
    (400, "CD"),
    (100, "C"),
    (90, "XC"),
    (50, "L"),
    (40, "XL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

fn as_roman(mut n: usize) -> String {
    let mut out = String::new();
    for &(value, digits) in ROMAN {
        while n >= value {
            out.push_str(digits);
            n -= value;
        }
    }
    out
}

fn roman(r: &Request) -> Done {
    let mut out = Vec::new();
    for (i, line) in r.text.lines().enumerate() {
        let s = line.trim().to_ascii_uppercase();
        if s.bytes().all(|b| b.is_ascii_digit()) {
            out.push(as_roman(whole(&s, "Decimal value", 1, 3999)?));
        } else {
            let mut remaining = s.as_str();
            let mut n = 0;
            for &(value, digits) in ROMAN {
                while let Some(rest) = remaining.strip_prefix(digits) {
                    remaining = rest;
                    n += value;
                }
            }
            if n > 3999 || !remaining.is_empty() || s != as_roman(n) {
                return Err(format!(
                    "Line {} is not canonical Roman notation (I–MMMCMXCIX).",
                    i + 1
                ));
            }
            out.push(n.to_string());
        }
    }
    plain(out.join("\n"))
}

fn percent(r: &Request) -> Done {
    let a = number(&r.text, "A")?;
    let b = number(r.arg(1), "B")?;
    let (result, unit) = match r.arg(0) {
        "A as % of B" => {
            if b == 0. {
                return Err("B cannot be zero for this ratio.".into());
            }
            (a / b * 100., "%")
        }
        "Change A to B" => {
            if a == 0. {
                return Err("Percentage change is undefined from zero.".into());
            }
            ((b - a) / a * 100., "%")
        }
        "Add B%" => (a * (1. + b / 100.), ""),
        "Discount B%" => (a * (1. - b / 100.), ""),
        _ => (a * (b / 100.), ""),
    };
    plain(format!("{}{unit}", fmt(finite(result)?)))
}

fn summary(r: &Request) -> Done {
    let mut values = Vec::new();
    let (mut sum, mut mean, mut m2) = (0., 0., 0.);
    for token in r
        .text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
    {
        let v = number(token, &format!("Item {}", values.len() + 1))?;
        values.push(v);
        sum = finite(sum + v)?;
        let delta = v - mean;
        mean += delta / values.len() as f64;
        m2 = finite(m2 + delta * (v - mean))?;
    }
    let len = values.len();
    let divisor = len.saturating_sub(usize::from(r.arg(0) == "Sample"));
    if divisor == 0 {
        return Err("Enter at least one number (two for sample deviation).".into());
    }
    values.sort_unstable_by(f64::total_cmp);
    let median = values[(len - 1) / 2] / 2. + values[len / 2] / 2.;
    let variance = m2 / divisor as f64;
    let mut out = format!("Count              {len}\n");
    for (name, n) in [
        ("Sum", sum),
        ("Mean", mean),
        ("Median", median),
        ("Minimum", values[0]),
        ("Maximum", values[len - 1]),
        ("Range", values[len - 1] - values[0]),
        ("Variance", variance),
        ("Std. deviation", variance.sqrt()),
    ] {
        let _ = writeln!(out, "{name:<18} {}", fmt(finite(n)?));
    }
    plain(out)
}

fn gcd(mut x: i128, mut y: i128) -> i128 {
    while y != 0 {
        (x, y) = (y, x % y);
    }
    x.abs()
}

fn fraction(r: &Request) -> Done {
    fn parse(s: &str) -> Result<(i128, i128), String> {
        let part = |s: &str| {
            s.trim()
                .parse::<i128>()
                .ok()
                .filter(|x| x.unsigned_abs() < 1_000_000_000_000_000)
                .ok_or("Use an integer or fraction like -3/4. Maximum 15 digits per part.")
        };
        let (n, d) = s.split_once('/').unwrap_or((s, "1"));
        let (n, d) = (part(n)?, part(d)?);
        if d == 0 {
            return Err("Denominator cannot be zero.".into());
        }
        Ok((n, d))
    }
    let (a, b) = parse(&r.text)?;
    let (c, d) = if r.arg(0) == "Simplify A" {
        (0, 1)
    } else {
        parse(r.arg(1))?
    };
    let (mut x, mut y) = match r.arg(0) {
        "A + B" => (a * d + b * c, b * d),
        "A − B" => (a * d - b * c, b * d),
        "A × B" => (a * c, b * d),
        "A ÷ B" => (a * d, b * c),
        _ => (a, b),
    };
    if y == 0 {
        return Err("Cannot divide by zero.".into());
    }
    let common = gcd(x, y) * y.signum();
    (x, y) = (x / common, y / common);
    let exact = if y == 1 {
        x.to_string()
    } else {
        format!("{x}/{y}")
    };
    plain(format!("{exact}\n\nDecimal: {}", fmt(x as f64 / y as f64)))
}

fn bits(r: &Request) -> Done {
    let value = int(r.text.trim(), None)?;
    let width = r.count(0, "Width", 8, 64)?;
    if value < 0 || value >= 1i128 << width {
        return Err(format!("Value must fit {width} unsigned bits."));
    }
    let signed = if value >= (1i128 << (width - 1)) {
        value - (1i128 << width)
    } else {
        value
    };
    let set = (0..width)
        .filter(|i| (1i128 << i) & value != 0)
        .map(|i| i.to_string())
        .collect::<Vec<_>>();
    let bytes = &value.to_le_bytes()[..width / 8];
    plain(format!(
        "{value:0width$b}\n\nUnsigned   {value}\nSigned     {signed}\nSet bits   {}  [{}]\n\nLittle-endian   {bytes:02X?}\nBig-endian      {:02X?}",
        set.len(),
        set.join(", "),
        bytes.iter().rev().collect::<Vec<_>>()
    ))
}

fn units(r: &Request) -> Done {
    let value = number(&r.text, "Value")?;
    for &(names, factors) in UNITS {
        if let Some(index) = names.iter().position(|s| *s == r.arg(0)) {
            let base = value * factors[index];
            let mut out = String::new();
            for (name, ratio) in names.iter().zip(factors) {
                let _ = writeln!(out, "{name:<10} {}", fmt(finite(base / ratio)?));
            }
            return plain(out);
        }
    }
    Err("Choose a source unit.".into())
}

fn temperature(r: &Request) -> Done {
    let n = number(&r.text, "Temperature")?;
    let kelvin = match r.arg(0) {
        "°F" => (n + 459.67) / 1.8,
        "K" => n,
        "°R" => n / 1.8,
        _ => n + 273.15,
    };
    if kelvin < 0. {
        return Err("This temperature is below absolute zero (0 K).".into());
    }
    let rankine = finite(kelvin * 1.8)?;
    plain(format!(
        "Celsius       {} °C\nFahrenheit    {} °F\nKelvin        {} K\nRankine       {} °R",
        fmt(kelvin - 273.15),
        fmt(rankine - 459.67),
        fmt(kelvin),
        fmt(rankine)
    ))
}

fn bytes_per(unit: &str) -> f64 {
    match unit.trim_end_matches("/s") {
        "kB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        "KiB" => 1024.,
        "MiB" => 1048576.,
        "GiB" => 1073741824.,
        "TiB" => 1099511627776.,
        "bit" => 0.125,
        "kbit" => 125.,
        "Mbit" => 125000.,
        "Gbit" => 125000000.,
        _ => 1.,
    }
}

fn storage(r: &Request) -> Done {
    let bytes = natural(&r.text, "Size")? * bytes_per(r.arg(0));
    let mut out = String::new();
    for unit in [
        "B", "kB", "MB", "GB", "TB", "KiB", "MiB", "GiB", "TiB", "bit", "kbit", "Mbit", "Gbit",
    ] {
        let _ = writeln!(out, "{unit:<6} {}", fmt(finite(bytes / bytes_per(unit))?));
    }
    plain(out)
}

fn transfer(r: &Request) -> Done {
    let bytes = natural(&r.text, "Total size")? * bytes_per(r.arg(0));
    let usable = positive(r.arg(3), "Usable bandwidth")?;
    if usable > 100. {
        return Err("Usable bandwidth cannot exceed 100%.".into());
    }
    let rate = finite(positive(r.arg(1), "Rate")? * bytes_per(r.arg(2)) * (usable / 100.))?;
    let seconds = finite(bytes / rate)?;
    if seconds > 1e12 {
        return Err("ETA is too large. Check the size and rate units.".into());
    }
    let t = seconds.ceil() as u64;
    plain(format!(
        "{}d {:02}h {:02}m {:02}s  (rounded up)\n\n{} seconds\nEffective rate  {} MB/s\nTotal size      {} MB",
        t / 86400,
        t / 3600 % 24,
        t / 60 % 60,
        t % 60,
        fmt(seconds),
        fmt(rate / 1e6),
        fmt(bytes / 1e6)
    ))
}

fn dimensions(r: &Request) -> Result<(usize, usize), String> {
    let (w, h) = r
        .text
        .split_once(['x', 'X', '×', ':'])
        .ok_or("Use width x height, for example 1600x900.")?;
    Ok((
        whole(w, "Width", 1, 1_000_000)?,
        whole(h, "Height", 1, 1_000_000)?,
    ))
}

fn ratio(r: &Request) -> Done {
    let (w, h) = dimensions(r)?;
    let common = gcd(w as i128, h as i128) as usize;
    let size = r.count(1, "Target size", 1, 1_000_000)?;
    let (next_w, next_h) = if r.arg(0) == "Width" {
        (size, (size * h + w / 2) / w)
    } else {
        ((size * w + h / 2) / h, size)
    };
    if next_w == 0 || next_h == 0 {
        return Err("The other dimension rounds to zero. Try a larger target.".into());
    }
    plain(format!(
        "{}:{}  ({}:1)\n\n{next_w} × {next_h} px\nRounded to the nearest pixel.",
        w / common,
        h / common,
        fmt(w as f64 / h as f64)
    ))
}

fn density(r: &Request) -> Done {
    let (w, h) = dimensions(r)?;
    let diagonal = positive(r.arg(0), "Diagonal in inches")?;
    let ppi = finite((w as f64).hypot(h as f64) / diagonal)?;
    let pitch = finite(25.4 / ppi)?;
    plain(format!(
        "{ppi:.2} pixels/in\nPitch: {} mm\nPanel: {:.2} × {:.2} cm\nPixels: {}",
        fmt(pitch),
        finite(w as f64 * pitch / 10.)?,
        finite(h as f64 * pitch / 10.)?,
        w * h
    ))
}

fn sequence(r: &Request) -> Done {
    let first = r
        .text
        .trim()
        .parse::<i64>()
        .map_err(|_| "Enter a signed 64-bit integer.")?;
    let step = r
        .arg(0)
        .trim()
        .parse::<i64>()
        .map_err(|_| "Step must be a signed 64-bit integer.")?;
    let count = r.count(1, "Count", 1, 50_000)?;
    let join = match r.arg(2) {
        "Comma" => ", ",
        "Space" => " ",
        _ => "\n",
    };
    plain(
        (0..count)
            .map(|i| (first as i128 + i as i128 * step as i128).to_string())
            .collect::<Vec<_>>()
            .join(join),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_negative_minimum_and_rejects_invalid_digits() {
        for radix in 2..=36 {
            assert_eq!(
                int(&in_base(i128::MIN, radix), Some(radix)).unwrap(),
                i128::MIN
            );
        }
        assert!(int("0b102", None).is_err());
        assert_eq!(int("-0xA", None).unwrap(), -10);
    }

    #[test]
    fn separates_bits_and_bytes_and_checks_bandwidth() {
        let (tool, mut r) = sample("transfer");
        r.text = "125".into();
        r.options = ["MB", "10", "Mbit/s", "100"].map(str::to_owned).to_vec();
        assert!(tool.run(&r).unwrap().text.contains("100 seconds"));
        r.options[1] = "0".into();
        assert!(tool.run(&r).is_err());
    }

    #[test]
    fn validates_roman_numerals_absolute_zero_and_division() {
        let (tool, mut r) = sample("roman");
        assert_eq!(tool.run(&r).unwrap().text, "MCMXCIV\n2026");
        r.text = "IIX".into();
        assert!(tool.run(&r).is_err());
        let (tool, mut r) = sample("temperature");
        r.text = "-274".into();
        assert!(tool.run(&r).is_err());
        let (tool, mut r) = sample("fraction");
        r.options[0] = "A ÷ B".into();
        r.options[1] = "0/2".into();
        assert!(tool.run(&r).is_err());
    }
}
