use super::*;
use serde_json::Value;

fn color([r, g, b, a]: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn colors(ui: &mut Ui, t: Palette, swatches: &[[u8; 4]]) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
    let width = rect.width() / swatches.len() as f32;
    let mut hover = None;
    for (i, &rgba) in swatches.iter().enumerate() {
        let start = rect.min + vec2(i as f32 * width, 0.);
        let area = Rect::from_min_size(start, vec2(width, rect.height()));
        ui.painter().rect_filled(area, 0, color(rgba));
        if ui.rect_contains_pointer(area) {
            hover = Some(format!("#{}", data_encoding::HEXUPPER.encode(&rgba)));
        }
    }
    ui.painter()
        .rect_stroke(rect, 0, Stroke::new(1_f32, t.line), StrokeKind::Inside);
    if let Some(hover) = hover {
        response.on_hover_text(hover);
    }
}

pub(super) fn strip(ui: &mut Ui, t: Palette, visual: &Preview) -> f32 {
    match visual {
        Preview::Colors(swatches) => {
            colors(ui, t, swatches);
            return 38.;
        }
        Preview::Contrast { fg, bg } => {
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.), Sense::hover());
            ui.painter().rect_filled(area, 6, color(*bg));
            ui.painter().text(
                area.center(),
                Align2::CENTER_CENTER,
                "Aa   The quick brown fox",
                FontId::proportional(17.),
                color(*fg),
            );
        }
        Preview::Gradient { colors, degrees } => {
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.), Sense::hover());
            gradient(ui, area, colors, *degrees);
        }
        _ => return 0.,
    }
    54.
}

fn gradient(ui: &Ui, area: Rect, colors: &[[u8; 4]], degrees: Option<f32>) {
    if !area.is_positive() {
        return;
    }
    let mut mesh = Mesh::default();
    let direction = degrees.map(|angle| {
        let (s, c) = angle.to_radians().sin_cos();
        vec2(s, -c) / (area.width() * s.abs() + area.height() * c.abs())
    });
    let (columns, rows) = (64u32, 12u32);
    for y in 0..=rows {
        for x in 0..=columns {
            let p = area.lerp_inside(vec2(x as f32 / columns as f32, y as f32 / rows as f32));
            let d = p - area.center();
            let fraction = match direction {
                Some(axis) => 0.5 + d.dot(axis),
                None => 2. * d.length() / area.size().length(),
            };
            let stop = fraction.clamp(0., 1.) * (colors.len() - 1) as f32;
            let i = (stop as usize).min(colors.len() - 2);
            let shade = color(colors[i]).lerp_to_gamma(color(colors[i + 1]), stop - i as f32);
            mesh.colored_vertex(p, shade);
            if x < columns && y < rows {
                let first = y * (columns + 1) + x;
                let next = first + columns + 1;
                mesh.add_triangle(first, first + 1, next);
                mesh.add_triangle(first + 1, next + 1, next);
            }
        }
    }
    ui.painter().add(mesh);
}

pub(super) fn show(ui: &mut Ui, t: Palette, preview: &Preview, height: f32, id: (&str, u64)) {
    if let Preview::Json(root) = preview {
        ScrollArea::both().max_height(height).auto_shrink([false,false]).id_salt(("tree",id)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.;
            ui.spacing_mut().interact_size.y = 22.;
            let mut remaining = 400;
            ui.push_id(id, |ui| json(ui, t, "root", root, 0, &mut remaining));
            if remaining == 0 {
                ui.label(pulse_ui::small(t, "Preview limited to 400 visible nodes. Collapse a branch or switch to Text."));
            }
        });
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    match preview {
        Preview::Qr { size, dark } => {
            let scale = (rect.width().min(rect.height()) / *size as f32).max(0.01);
            let scale = if scale >= 1. { scale.floor() } else { scale };
            let area = Rect::from_center_size(rect.center(), Vec2::splat(*size as f32 * scale));
            ui.painter().rect_filled(area, 0, Color32::WHITE);
            for (row, cells) in dark.chunks(*size).enumerate() {
                let mut x = 0;
                while x < *size {
                    if !cells[x] {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < *size && cells[x] {
                        x += 1;
                    }
                    let min = area.min + vec2(start as f32, row as f32) * scale;
                    let size = vec2((x - start) as f32, 1.) * scale;
                    ui.painter()
                        .rect_filled(Rect::from_min_size(min, size), 0, Color32::BLACK);
                }
            }
        }
        Preview::Placeholder {
            size,
            fg,
            bg,
            label,
            font_size,
        } => {
            let dim = vec2(size[0] as f32, size[1] as f32);
            let zoom = (rect.width() / dim.x).min(rect.height() / dim.y);
            let area = Rect::from_center_size(rect.center(), dim * zoom);
            let font_size = *font_size * zoom;
            let painter = ui.painter().with_clip_rect(area);
            painter.rect_filled(area, 0, color(*bg));
            if font_size >= 1. {
                painter.text(
                    area.center(),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional(font_size),
                    color(*fg),
                );
            }
        }
        _ => {}
    }
}

fn excerpt(s: &str) -> String {
    if s.len() <= 180 {
        s.into()
    } else {
        format!("{}…", &s[..s.floor_char_boundary(180)])
    }
}

fn json(ui: &mut Ui, t: Palette, name: &str, value: &Value, depth: usize, remaining: &mut usize) {
    if *remaining == 0 {
        return;
    }
    *remaining -= 1;
    let name = excerpt(name);
    let label = match value {
        Value::Array(a) => format!("{name}  [ {} ]", a.len()),
        Value::Object(m) => format!("{name}  {{ {} }}", m.len()),
        _ => {
            let (s, color) = match value {
                Value::String(s) => (format!("{:?}", excerpt(s)), t.series[0]),
                Value::Number(n) => (n.to_string(), t.series[2]),
                Value::Bool(b) => (b.to_string(), t.series[3]),
                _ => ("null".into(), t.sub),
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{name}:")).monospace());
                ui.label(RichText::new(s).monospace().color(color));
            });
            return;
        }
    };
    if depth >= 24 {
        ui.label(pulse_ui::small(
            t,
            format!("{label}  ·  deeper levels in Text"),
        ));
        return;
    }
    CollapsingHeader::new(RichText::new(label).monospace().color(t.accent))
        .default_open(depth == 0)
        .show(ui, |ui| match value {
            Value::Array(a) => {
                for (i, v) in a.iter().enumerate() {
                    if *remaining == 0 {
                        break;
                    }
                    ui.push_id(i, |ui| {
                        json(ui, t, &format!("[{i}]"), v, depth + 1, remaining)
                    });
                }
            }
            Value::Object(m) => {
                for (i, (key, v)) in m.iter().enumerate() {
                    if *remaining == 0 {
                        break;
                    }
                    ui.push_id(i, |ui| json(ui, t, key, v, depth + 1, remaining));
                }
            }
            _ => {}
        });
}
