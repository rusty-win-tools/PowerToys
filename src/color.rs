use pulse_ui::{Shell, egui::*};

type Rgb = [u8; 3];

fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn hsl(rgb: Rgb) -> [f64; 3] {
    let [r, g, b] = rgb.map(|c| f64::from(c) / 255.);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let span = max - min;
    let l = (max + min) / 2.;
    if span == 0. {
        return [0., 0., l * 100.];
    }
    let h = if max == r {
        (g - b) / span
    } else if max == g {
        2. + (b - r) / span
    } else {
        4. + (r - g) / span
    };
    let s = span / (1. - (2. * l - 1.).abs());
    [h.rem_euclid(6.) * 60., s * 100., l * 100.]
}

fn css_hsl(rgb: Rgb) -> String {
    let [h, s, l] = hsl(rgb);
    format!("hsl({h:.2}, {s:.2}%, {l:.2}%)")
}

fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
    let a = s * l.min(1. - l);
    [0., 8., 4.].map(|n| {
        let k = (n + h / 30.) % 12.;
        let f = l - a * (k - 3.).min(9. - k).clamp(-1., 1.);
        (f * 255.).round() as u8
    })
}

fn parse(input: &str) -> Option<Rgb> {
    let input = input.trim().to_ascii_lowercase();
    let args = |start: &str| {
        let s = input.strip_prefix(start)?.strip_suffix(')')?;
        let mut args = s.split(',').map(str::trim);
        let triplet = [args.next()?, args.next()?, args.next()?];
        args.next().is_none().then_some(triplet)
    };
    if let Some([r, g, b]) = args("rgb(") {
        return Some([r.parse().ok()?, g.parse().ok()?, b.parse().ok()?]);
    }
    if let Some([h, s, l]) = args("hsl(") {
        let percent = |v: &str| {
            let n = v.strip_suffix('%')?.parse::<f64>().ok()?;
            (0. ..=100.).contains(&n).then_some(n / 100.)
        };
        let h = h.strip_suffix("deg").unwrap_or(h).parse::<f64>().ok()?;
        if !h.is_finite() {
            return None;
        }
        return Some(from_hsl(h.rem_euclid(360.), percent(s)?, percent(l)?));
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

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let luminance = |c: Rgb| {
        let [r, g, b] = c.map(|channel| {
            let v = f64::from(channel) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub struct Mixer {
    ink: Rgb,
    paper: Rgb,
    field: String,
}

impl Mixer {
    pub fn new(ink: Rgb) -> Self {
        let paper = if contrast(ink, [0; 3]) > contrast(ink, [255; 3]) {
            [0; 3]
        } else {
            [255; 3]
        };
        Self {
            ink,
            paper,
            field: hex(ink),
        }
    }

    pub fn set(&mut self, ink: Rgb) {
        self.ink = ink;
        self.field = hex(ink);
    }

    pub fn show(&mut self, ui: &mut Ui, shell: &mut Shell) {
        let t = shell.t;
        ui.columns(2, |cols| {
            pulse_ui::panel(&mut cols[0], t, |ui| {
                ui.horizontal(|ui| {
                    ui.label(pulse_ui::section("Ink"));
                    if ui.color_edit_button_srgb(&mut self.ink).changed() {
                        self.field = hex(self.ink);
                    }
                    ui.label(RichText::new(hex(self.ink)).monospace());
                });
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 56.), Sense::hover());
                ui.painter().rect_filled(
                    r,
                    8,
                    Color32::from_rgb(self.ink[0], self.ink[1], self.ink[2]),
                );
                ui.horizontal(|ui| {
                    let field = ui.add(
                        TextEdit::singleline(&mut self.field)
                            .desired_width((ui.available_width() - 98.).max(80.))
                            .char_limit(100)
                            .hint_text("HEX, rgb(…) or hsl(…)"),
                    );
                    let parsed = parse(&self.field);
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (ui
                        .add_enabled(parsed.is_some(), Button::new("Apply"))
                        .clicked()
                        || enter)
                        && let Some(rgb) = parsed
                    {
                        self.set(rgb);
                    }
                });
                if parse(&self.field).is_none() {
                    ui.colored_label(t.warning, "Use #39A, #3399AA or a CSS value as below.");
                }
                ui.spacing_mut().slider_width = (ui.available_width() - 110.).max(70.);
                ui.spacing_mut().item_spacing.y = 3.;
                let before = self.ink;
                for (name, v) in ["R", "G", "B"].into_iter().zip(&mut self.ink) {
                    ui.horizontal(|ui| {
                        ui.label(name);
                        ui.add(Slider::new(v, 0..=255));
                    });
                }
                if self.ink != before {
                    self.field = hex(self.ink);
                }
            });
            pulse_ui::panel(&mut cols[1], t, |ui| {
                ui.label(pulse_ui::section("Contrast check"));
                ui.horizontal(|ui| {
                    ui.color_edit_button_srgb(&mut self.paper);
                    ui.label("Paper");
                    ui.label(RichText::new(hex(self.paper)).monospace());
                    if ui.button("Swap").clicked() {
                        std::mem::swap(&mut self.ink, &mut self.paper);
                        self.field = hex(self.ink);
                    }
                });
                let [r, g, b] = self.paper;
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 72.), Sense::hover());
                ui.painter()
                    .rect_filled(rect, 8, Color32::from_rgb(r, g, b));
                let [r, g, b] = self.ink;
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "Aa   In living color",
                    pulse_ui::bold(22.),
                    Color32::from_rgb(r, g, b),
                );
                ui.horizontal(|ui| {
                    if ui.button("White").clicked() {
                        self.paper = [255; 3];
                    }
                    if ui.button("Black").clicked() {
                        self.paper = [0; 3];
                    }
                });
                let ratio = contrast(self.ink, self.paper);
                let status = if ratio >= 4.5 {
                    "AA · regular text"
                } else if ratio >= 3. {
                    "AA · large text only"
                } else {
                    "Below AA"
                };
                ui.label(
                    RichText::new(format!("{ratio:.2} : 1    {status}"))
                        .color(if ratio >= 4.5 { t.accent } else { t.warning })
                        .font(pulse_ui::bold(16.)),
                );
                ui.label(pulse_ui::small(
                    t,
                    "WCAG 2 · 4.5:1 regular, 3:1 large text.",
                ));
            });
        });
        pulse_ui::panel(ui, t, |ui| {
            ui.spacing_mut().item_spacing.y = 4.;
            let [r, g, b] = self.ink;
            for (format, value) in [
                ("HEX", hex(self.ink)),
                ("RGB", format!("rgb({r}, {g}, {b})")),
                ("HSL", css_hsl(self.ink)),
            ] {
                ui.horizontal(|ui| {
                    ui.add_sized([50., 25.], Label::new(pulse_ui::small(t, format)));
                    ui.monospace(&value);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button("Copy")
                            .on_hover_text(format!("Copy {format}"))
                            .clicked()
                        {
                            ui.ctx().copy_text(value);
                            shell.notice(format!("{format} copied."));
                        }
                    });
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_color_roundtrips_across_hue_wrap_and_neutrals() {
        for c in [
            [0; 3],
            [255; 3],
            [128; 3],
            [255, 0, 1],
            [60, 20, 100],
            [0, 255, 255],
            [223, 187, 14],
        ] {
            assert_eq!(parse(&css_hsl(c)), Some(c));
            assert_eq!(parse(&hex(c)), Some(c));
        }
        assert_eq!(parse("hsl(-120deg, 100%, 50%)"), Some([0, 0, 255]));
        assert_eq!(parse("#3aB"), Some([51, 170, 187]));
        assert_eq!(parse("RGB(6, 42, 99)"), Some([6, 42, 99]));
    }

    #[test]
    fn malformed_values_do_not_silently_change_a_channel() {
        for s in [
            "#AB🙂",
            "rgb(256,0,0)",
            "rgb(1,2,3,4)",
            "#1234",
            "hsl(NaN, 0%, 0%)",
            "hsl(12, 105%, 5%)",
        ] {
            assert_eq!(parse(s), None);
        }
    }

    #[test]
    fn contrast_uses_linear_srgb_and_is_symmetric() {
        assert!((contrast([0; 3], [255; 3]) - 21.).abs() < 1e-6);
        assert!(contrast([255; 3], [119; 3]) < 4.5);
        assert!(contrast([118; 3], [255; 3]) > 4.5);
    }
}
