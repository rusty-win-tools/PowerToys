use crate::gesture::{Shape, Stroke};
use pulse_ui::{
    self as ui, Palette,
    egui::{self, *},
};

#[derive(Default)]
pub struct Pad {
    stroke: Stroke,
    drawing: bool,
    pub result: Option<Result<Shape, &'static str>>,
}

fn paint_path(painter: &Painter, t: Palette, points: Vec<Pos2>, width: f32) {
    if let (Some(&start), Some(&end)) = (points.first(), points.last()) {
        painter.add(egui::Shape::line(
            points,
            egui::Stroke::new(width, t.accent),
        ));
        painter.circle(
            start,
            width * 1.6,
            t.base,
            egui::Stroke::new(width * 0.65, t.accent),
        );
        painter.circle_filled(end, width * 1.55, t.series[3]);
    }
}

pub fn thumbnail(ui: &mut Ui, t: Palette, shape: &Shape, size: f32, remove: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::splat(size),
        if remove {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 7., t.base);
    let points = shape
        .0
        .iter()
        .map(|p| rect.center() + vec2(p[0], p[1]) * (size - 14.))
        .collect();
    paint_path(&painter, t, points, 1.8);
    if remove {
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Remove example"));
        if response.hovered() || response.has_focus() {
            painter.rect_stroke(rect, 7., (1.5, t.danger), StrokeKind::Inside);
        }
        return response
            .on_hover_text("Remove example from draft")
            .clicked();
    }
    false
}

impl Pad {
    pub fn show(&mut self, ui: &mut Ui, t: Palette) {
        let height = (ui.ctx().content_rect().height() * 0.36).clamp(210., 340.);
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::drag());
        let response = response.on_hover_cursor(CursorIcon::Crosshair);
        let bounds = rect.shrink(6.);
        let point = |p: Pos2| {
            let v = bounds.clamp(p) - rect.min;
            [v.x, v.y]
        };
        let started = response.drag_started_by(PointerButton::Primary);
        if started {
            *self = Self::default();
            self.drawing = true;
            if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                self.stroke.push(point(p));
            }
        }
        if self.drawing {
            ui.input(|i| {
                let mut active = !started;
                for event in &i.events {
                    match *event {
                        Event::PointerButton {
                            button: PointerButton::Primary,
                            pressed: true,
                            ..
                        } => active = true,
                        Event::PointerMoved(p) if active => self.stroke.push(point(p)),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed: false,
                            ..
                        } if active => {
                            self.stroke.push(point(pos));
                            break;
                        }
                        _ => {}
                    }
                }
            });
            if response.drag_stopped_by(PointerButton::Primary) {
                self.drawing = false;
                self.result = Some(self.stroke.normalize());
            } else if !ui.input(|i| i.pointer.primary_down()) {
                *self = Self::default();
            }
        }
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 10., t.base);
        p.rect_stroke(
            rect,
            10.,
            (1., if self.drawing { t.accent } else { t.line }),
            StrokeKind::Inside,
        );
        let grid = (rect.width().min(rect.height()) / 9.).max(22.);
        for x in 1..(rect.width() / grid) as usize {
            for y in 1..(rect.height() / grid) as usize {
                p.circle_filled(rect.min + vec2(x as f32, y as f32) * grid, 1.2, t.line);
            }
        }
        if self.stroke.points.is_empty() {
            p.text(
                rect.center() - vec2(0., 12.),
                Align2::CENTER_CENTER,
                "Draw one stroke",
                ui::bold(18.),
                t.ink,
            );
            p.text(
                rect.center() + vec2(0., 14.),
                Align2::CENTER_CENTER,
                "Hold the left mouse button",
                FontId::proportional(14.),
                t.sub,
            );
        } else {
            let points = self
                .stroke
                .points
                .iter()
                .map(|q| rect.min + vec2(q[0], q[1]))
                .collect();
            paint_path(&p, t, points, 3.);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_uses_only_the_primary_drag_between_press_and_release() {
        let ctx = Context::default();
        let mut fonts = FontDefinitions::default();
        fonts.families.insert(
            FontFamily::Name("Semibold".into()),
            fonts.families[&FontFamily::Proportional].clone(),
        );
        ctx.set_fonts(fonts);
        let mut pad = Pad::default();
        let mut frame = |events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(480., 360.))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default()
                    .show(ctx, |ui| pad.show(ui, Palette::new(false, "Gesture")));
            });
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let start = pos2(100., 60.);
        let end = pos2(230., 60.);
        frame(vec![]);
        frame(vec![
            Event::PointerMoved(pos2(20., 130.)),
            Event::PointerMoved(start),
            button(start, true),
        ]);
        frame(vec![Event::PointerMoved(pos2(180., 60.))]);
        frame(vec![
            button(end, false),
            Event::PointerMoved(pos2(210., 160.)),
        ]);
        let shape = pad.result.unwrap().unwrap();
        assert!(shape.0.iter().all(|p| p[1].abs() < 0.01));
        assert!(shape.0.first().unwrap()[0] < shape.0.last().unwrap()[0]);
    }
}
