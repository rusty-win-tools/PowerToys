use crate::{
    looks::{Brush, Effect, Theme as CanvasTheme},
    trail::Trail,
};
use pulse_ui::{Palette, egui::*};
use std::{f32::consts::TAU, time::Duration};

const SWATCHES: [[u8; 3]; 7] = [
    [255, 115, 193],
    [255, 129, 110],
    [255, 198, 92],
    [105, 225, 203],
    [94, 197, 255],
    [164, 149, 255],
    [244, 245, 255],
];

pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn backdrop(p: &Painter, r: Rect, theme: CanvasTheme) -> Color32 {
    let rgb = Color32::from_rgb;
    let (base, glow, ink) = match theme {
        CanvasTheme::Midnight => (rgb(9, 13, 36), rgb(39, 41, 88), rgb(212, 222, 255)),
        CanvasTheme::Plum => (rgb(39, 13, 46), rgb(85, 32, 73), rgb(255, 224, 245)),
        CanvasTheme::Lagoon => (rgb(3, 29, 44), rgb(14, 72, 83), rgb(188, 248, 243)),
        CanvasTheme::Paper => (rgb(245, 239, 233), rgb(255, 251, 244), rgb(77, 50, 76)),
    };
    p.rect_filled(r, 12, base);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(r.center(), glow);
    for corner in [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ] {
        mesh.colored_vertex(corner, Color32::TRANSPARENT);
    }
    for i in 1..=4 {
        mesh.add_triangle(0, i, 1 + i % 4);
    }
    p.add(Shape::mesh(mesh));
    let step = (r.width() / 22.).clamp(24., 62.);
    for x in 0..(r.width() / step) as i32 {
        for y in 0..(r.height() / step) as i32 {
            let point = r.min + vec2((x as f32 + 0.5) * step, (y as f32 + 0.5) * step);
            p.circle_filled(point, 1., ink.gamma_multiply(0.16));
        }
    }
    p.rect_stroke(
        r,
        12,
        Stroke::new(1_f32, ink.gamma_multiply(0.24)),
        StrokeKind::Inside,
    );
    ink
}

fn proof(painter: &Painter, rect: Rect, brush: Brush) {
    let mut trail = Trail::default();
    let now = brush.lifetime() * 0.83;
    let w = (rect.width() * 0.78).min(320.);
    let h = (rect.height() * 0.24).min(58.);
    for i in 0..=64 {
        let t = i as f32 / 64.;
        let point = rect.center() + vec2((t - 0.5) * w, (t * TAU + 0.52).sin() * h);
        trail.step(brush, f64::from(t) * now, Some(point));
    }
    trail.draw(brush, now, Vec2::ZERO, |mark| mark.paint(painter));
}

pub fn preview(ui: &mut Ui, height: f32, brush: Brush) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter().with_clip_rect(rect);
        backdrop(&p, rect, brush.look.theme);
        proof(&p, rect.shrink(4.), brush);
    }
}

#[derive(Default)]
pub struct Studio {
    trail: Trail,
    pub demo: bool,
}

impl Studio {
    pub fn toggle_demo(&mut self) {
        self.demo = !self.demo;
        self.trail = Trail::default();
    }

    pub fn show(&mut self, ui: &mut Ui, t: Palette, brush: &mut Brush, height: f32) {
        let before = *brush;
        let width = ui.available_width();
        let controls_width = (width * 0.34).clamp(270., 340.);
        let canvas_width = (width - controls_width - ui.spacing().item_spacing.x).max(200.);
        ui.horizontal_top(|ui| {
            let (r, response) =
                ui.allocate_exact_size(vec2(canvas_width, height.max(420.)), Sense::hover());
            self.canvas(ui, r, &response, *brush);
            ui.vertical(|ui| {
                pulse_ui::panel(ui, t, |ui| controls(ui, t, brush));
            });
        });
        if before != *brush {
            self.trail = Trail::default();
            if brush.reduced {
                self.demo = false;
            }
            ui.ctx().request_repaint();
        }
    }

    fn canvas(&mut self, ui: &Ui, rect: Rect, response: &Response, brush: Brush) {
        let p = ui.painter().with_clip_rect(rect);
        let ink = backdrop(&p, rect, brush.look.theme);
        let now = ui.input(|i| i.time);
        let point = if self.demo {
            let t = (now % 300.) as f32 * TAU / 5.;
            let position = rect.center()
                + vec2(
                    rect.width() * 0.34 * t.sin(),
                    rect.height() * 0.24 * (2. * t).sin(),
                );
            Some(position)
        } else {
            response.hover_pos()
        };
        self.trail.step(brush, now, point);
        if !self.trail.active() && point.is_none() {
            proof(&p, rect.shrink(14.), brush);
        } else {
            self.trail
                .draw(brush, now, Vec2::ZERO, |mark| mark.paint(&p));
        }
        if self.demo || self.trail.active() {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        let label = if self.demo {
            "Demo loop   ·   Ctrl+D to stop"
        } else if brush.reduced {
            "Reduced motion   ·   180 ms fade"
        } else {
            "Move here to draw   ·   No clicks needed"
        };
        p.text(
            rect.left_top() + vec2(18., 18.),
            Align2::LEFT_TOP,
            brush.look.effect.name(),
            pulse_ui::bold(17.),
            ink,
        );
        p.text(
            rect.center_bottom() - vec2(0., 18.),
            Align2::CENTER_BOTTOM,
            label,
            pulse_ui::bold(13.),
            ink,
        );
        if self.demo
            && let Some(tip) = point
        {
            p.circle_stroke(tip, 8., Stroke::new(1.5_f32, ink));
            p.circle_filled(tip, 2.5, ink);
        }
    }
}

fn controls(ui: &mut Ui, t: Palette, brush: &mut Brush) {
    let look = &mut brush.look;
    ui.spacing_mut().item_spacing = vec2(5., 6.);
    ui.spacing_mut().button_padding = vec2(7., 4.);
    ui.spacing_mut().interact_size.y = 31.;
    ui.label(pulse_ui::section("Trail style"));
    for pair in Effect::ALL.chunks(2) {
        ui.columns(2, |cols| {
            for (col, &effect) in cols.iter_mut().zip(pair) {
                let active = effect == look.effect;
                let button = Button::new(
                    RichText::new(effect.name())
                        .font(pulse_ui::bold(14.))
                        .color(if active { t.accent } else { t.ink }),
                )
                .fill(if active { t.hover } else { t.surface })
                .stroke(Stroke::new(1_f32, if active { t.accent } else { t.line }));
                if col
                    .add_sized([col.available_width(), 31.], button)
                    .clicked()
                {
                    look.effect = effect;
                }
            }
        });
    }
    ui.horizontal(|ui| {
        ui.label("Color");
        ui.color_edit_button_srgb(&mut look.color)
            .on_hover_text("Mix your own color");
        ui.monospace(hex(look.color));
    });
    ui.horizontal(|ui| {
        for color in SWATCHES {
            let active = color == look.color;
            let (r, button) = ui.allocate_exact_size(Vec2::splat(25.), Sense::click());
            button.widget_info(|| {
                WidgetInfo::selected(
                    WidgetType::SelectableLabel,
                    ui.is_enabled(),
                    active,
                    hex(color),
                )
            });
            let [red, green, blue] = color;
            ui.painter()
                .circle_filled(r.center(), 9., Color32::from_rgb(red, green, blue));
            if active || button.has_focus() || button.hovered() {
                ui.painter()
                    .circle_stroke(r.center(), 11.5, Stroke::new(1.5_f32, t.ink));
            }
            if button.on_hover_text(hex(color)).clicked() {
                look.color = color;
            }
        }
    });
    ui.spacing_mut().slider_width = (ui.available_width() - 145.).max(70.);
    let slider = |ui: &mut Ui, title: &str, control: Slider<'_>| {
        ui.horizontal(|ui| {
            ui.add_sized([67., 26.], Label::new(title).halign(Align::Min));
            ui.add(control);
        });
    };
    slider(
        ui,
        "Intensity",
        Slider::new(&mut look.intensity, 15..=100).suffix("%"),
    );
    slider(
        ui,
        "Size",
        Slider::new(&mut look.size, 50..=160).suffix("%"),
    );
    if brush.reduced {
        let mut fixed = 180;
        ui.add_enabled_ui(false, |ui| {
            slider(
                ui,
                "Fade",
                Slider::new(&mut fixed, 180..=1400).suffix(" ms"),
            )
        });
    } else {
        slider(
            ui,
            "Fade",
            Slider::new(&mut look.tail_ms, 200..=1400)
                .suffix(" ms")
                .step_by(10.),
        );
    }
    ComboBox::from_id_salt("background")
        .width(ui.available_width())
        .selected_text(format!("Canvas   ·   {}", look.theme.name()))
        .show_ui(ui, |ui| {
            for theme in CanvasTheme::ALL {
                ui.selectable_value(&mut look.theme, theme, theme.name());
            }
        });
    ui.checkbox(&mut brush.reduced, "Reduced motion")
        .on_hover_text(
            "No drift, spin or demo. Short 180 ms trails. Stops a running overlay when enabled.",
        );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_fit_the_compact_studio_alongside_a_real_canvas() {
        let ctx = Context::default();
        let mut fonts = FontDefinitions::default();
        fonts.families.insert(
            FontFamily::Name("Semibold".into()),
            fonts.families[&FontFamily::Proportional].clone(),
        );
        ctx.set_fonts(fonts);
        let palette = Palette::new(false, "MouseFunny");
        palette.apply(&ctx, false);
        let mut studio = Studio::default();
        for reduced in [false, true] {
            let mut brush = Brush {
                reduced,
                ..Default::default()
            };
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(646., 460.))),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    studio.show(ui, palette, &mut brush, 420.);
                    assert!(ui.min_size().x <= 646.5, "{:?}", ui.min_size());
                    assert!(ui.min_size().y <= 460., "{:?}", ui.min_size());
                });
            });
            assert!(!output.shapes.is_empty());
        }
    }
}
