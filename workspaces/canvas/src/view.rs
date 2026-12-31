use crate::{
    Action,
    document::{Annotation, Area, Transform, Update},
    pixels::{Mark, Shape},
    worker::Job,
};
use pulse_ui::{Palette, egui::*};

pub const TOOLS: &[(&str, &str)] = &[
    ("\u{e76d}", "Pen"),
    ("\u{e7c9}", "Arrow"),
    ("\u{e739}", "Box"),
    ("\u{e8d2}", "Text"),
    ("\u{e7a8}", "Crop"),
    ("\u{e7c2}", "Pan"),
    ("\u{e8b5}", "Product shots"),
];
pub const STUDIO: usize = 6;
const TEXT: usize = 3;
const CROP: usize = 4;
const PAN: usize = 5;
const COLORS: [[u8; 3]; 6] = [
    [244, 56, 78],
    [255, 182, 30],
    [11, 179, 127],
    [45, 114, 244],
    [18, 24, 38],
    [255, 255, 255],
];

pub struct Tools {
    pub index: usize,
    rgb: [u8; 3],
    width: f32,
    height: f32,
    text: String,
    focus_label: bool,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            index: 0,
            rgb: COLORS[0],
            width: 5.,
            height: 36.,
            text: String::new(),
            focus_label: false,
        }
    }
}

impl Tools {
    pub fn changed(&mut self) {
        self.focus_label = self.index == TEXT;
    }

    fn annotation(&self, at: Pos2) -> Annotation {
        if self.index == TEXT {
            Annotation::Label {
                at,
                height: self.height,
                rgb: self.rgb,
                text: self.text.clone(),
            }
        } else {
            let shape = [Shape::Pen, Shape::Arrow, Shape::Box][self.index];
            Annotation::Ink(Mark::new(shape, self.width, self.rgb, at))
        }
    }

    pub fn options(&mut self, ui: &mut Ui, t: Palette, crop: &mut Option<Area>) -> Option<Action> {
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.set_min_height(pulse_ui::CONTROL);
            ui.spacing_mut().item_spacing.x = 6.;
            ui.label(pulse_ui::section(TOOLS[self.index].1));
            ui.add_space(6.);
            if self.index < CROP {
                for rgb in COLORS {
                    let (rect, r) = ui.allocate_exact_size(vec2(23., 30.), Sense::click());
                    let [red, green, blue] = rgb;
                    let color = Color32::from_rgb(red, green, blue);
                    ui.painter().circle_filled(rect.center(), 8., color);
                    if self.rgb == rgb || r.hovered() {
                        ui.painter()
                            .circle_stroke(rect.center(), 11., Stroke::new(1.5_f32, t.ink));
                    }
                    if r.on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(format!("#{red:02x}{green:02x}{blue:02x}"))
                        .clicked()
                    {
                        self.rgb = rgb;
                    }
                }
                ui.color_edit_button_srgb(&mut self.rgb)
                    .on_hover_text("Custom ink color");
                ui.add_space(5.);
                if self.index == TEXT {
                    ui.add(
                        DragValue::new(&mut self.height)
                            .range(8..=200)
                            .suffix(" px"),
                    )
                    .on_hover_text("Text height in image pixels");
                    let r = ui.add(
                        TextEdit::singleline(&mut self.text)
                            .hint_text("Type, then click the image")
                            .char_limit(180)
                            .desired_width((ui.available_width() - 12.).clamp(165., 410.))
                            .margin(Margin::same(7)),
                    );
                    if self.focus_label {
                        r.request_focus();
                        self.focus_label = false;
                    }
                } else {
                    ui.add(DragValue::new(&mut self.width).range(1..=100).suffix(" px"))
                        .on_hover_text("Ink width in image pixels");
                    if ui.available_width() > 189. {
                        ui.label(pulse_ui::small(t, "Drag on the image to draw"));
                    }
                }
            } else if self.index == CROP {
                if let Some(area) = *crop {
                    ui.label(format!("{} × {} px", area.w, area.h));
                    if pulse_ui::primary(ui, t, "Apply crop")
                        .on_hover_text("Enter")
                        .clicked()
                    {
                        action = Some(Action::Job(Job::Transform(Transform::Crop(area))));
                    }
                    if ui.button("Cancel").on_hover_text("Esc").clicked() {
                        *crop = None;
                    }
                } else {
                    ui.label(pulse_ui::small(
                        t,
                        "Drag a rectangle to keep. Enter applies it; Esc cancels.",
                    ));
                }
            } else {
                ui.label(pulse_ui::small(
                    t,
                    "Drag to move the image. Scroll to zoom at the pointer.",
                ));
            }
        });
        action
    }
}

#[derive(Default)]
pub struct Camera {
    zoom: Option<f32>,
    pan: Vec2,
    pub percent: f32,
}

impl Camera {
    pub fn fit(&mut self) {
        *self = Self::default();
    }

    pub fn actual(&mut self) {
        self.zoom = Some(1.);
        self.pan = Vec2::ZERO;
    }

    pub fn zoom_by(&mut self, by: f32, anchor: Vec2) {
        let old = self.zoom.unwrap_or(self.percent / 100.).max(0.001);
        let new = (old * by).clamp(0.01, 64.);
        self.pan = anchor - (anchor - self.pan) * (new / old);
        self.zoom = Some(new);
    }

    pub fn pan_by(&mut self, delta: Vec2) {
        self.pan += delta;
    }

    pub fn image_rect(&mut self, view: Rect, pixels: Vec2, ppp: f32) -> Rect {
        let fit = ((view.size() - Vec2::splat(32.)) / pixels)
            .min_elem()
            .max(0.001);
        let zoom = self.zoom.unwrap_or((fit * ppp).min(1.));
        let size = pixels * (zoom / ppp);
        let limit = ((view.size() + size) * 0.5 - Vec2::splat(32.)).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-limit, limit);
        self.percent = zoom * 100.;
        let min = view.center() + self.pan - size * 0.5;
        Rect::from_min_size(
            pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp),
            size,
        )
    }
}

enum Gesture {
    Pan(PointerButton, Pos2),
    Crop(Pos2),
    Draw(Annotation),
}

#[derive(Default)]
pub struct Surface {
    texture: Option<TextureHandle>,
    checker: Option<TextureHandle>,
    pub camera: Camera,
    pub crop: Option<Area>,
    drag: Option<Gesture>,
}

impl Surface {
    pub fn dimensions(&self) -> Option<(u32, u32)> {
        self.texture
            .as_ref()
            .map(|tex| (tex.size()[0] as u32, tex.size()[1] as u32))
    }

    pub fn update(&mut self, ctx: &Context, change: Update) {
        const FILTER: TextureOptions = TextureOptions {
            magnification: TextureFilter::Nearest,
            ..TextureOptions::LINEAR
        };
        if let Some(area) = change.area {
            if let Some(texture) = &mut self.texture {
                texture.set_partial([area.x as usize, area.y as usize], change.image, FILTER);
            }
        } else {
            self.texture = Some(ctx.load_texture("canvas", change.image, FILTER));
            self.camera.fit();
            self.crop = None;
        }
    }

    pub fn cancel(&mut self) -> bool {
        self.crop = None;
        matches!(self.drag.take(), Some(Gesture::Draw(_)))
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        t: Palette,
        tools: &mut Tools,
        enabled: bool,
    ) -> Option<Action> {
        let texture = self.texture.as_ref()?;
        let id = texture.id();
        let pixels = texture.size_vec2();
        let (view, r) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let mut action = None;
        let space = ui.input(|i| i.key_down(Key::Space));
        if enabled && r.contains_pointer() && !self.dragging() {
            let (scroll, pinch, anchor) = ui.input(|i| {
                (
                    i.raw_scroll_delta.y,
                    i.zoom_delta(),
                    i.pointer.hover_pos().unwrap_or(view.center()),
                )
            });
            let factor = if pinch != 1. {
                pinch
            } else {
                (scroll * 0.003).exp()
            };
            if factor != 1. {
                self.camera.zoom_by(factor, anchor - view.center());
            }
            ui.ctx().set_cursor_icon(if space || tools.index == PAN {
                CursorIcon::Grab
            } else if tools.index == TEXT {
                CursorIcon::Text
            } else {
                CursorIcon::Crosshair
            });
        }
        let ppp = ui.ctx().pixels_per_point();
        let previous_zoom = self.camera.percent;
        let mut image = self.camera.image_rect(view, pixels, ppp);
        if self.camera.percent != previous_zoom {
            ui.ctx().request_repaint();
        }
        if enabled {
            action = self.pointer(ui, &r, image, pixels, tools, space);
            image = self.camera.image_rect(view, pixels, ppp);
            r.context_menu(|ui| {
                for (label, selected) in [
                    ("Fit image", Action::Fit),
                    ("Actual pixels", Action::Actual),
                    ("Resize…", Action::Resize),
                    (
                        "Rotate right",
                        Action::Job(Job::Transform(Transform::Right)),
                    ),
                    ("Copy image", Action::Job(Job::Copy)),
                    ("Save as…", Action::Save),
                ] {
                    if ui.button(label).clicked() {
                        action = Some(selected);
                        ui.close();
                    }
                }
            });
        }
        let p = ui.painter_at(view);
        p.rect_filled(view, 12, t.panel);
        p.rect_stroke(view, 12, Stroke::new(1_f32, t.line), StrokeKind::Inside);
        let p = p.with_clip_rect(view.shrink(3.));
        let checker = self.checker.get_or_insert_with(|| {
            let a = Color32::from_gray(230);
            let b = Color32::from_gray(204);
            ui.ctx().load_texture(
                "transparency",
                ColorImage::new([2, 2], vec![a, b, b, a]),
                TextureOptions::NEAREST_REPEAT,
            )
        });
        p.image(
            checker.id(),
            image,
            Rect::from_min_size(Pos2::ZERO, image.size() / 20.),
            Color32::WHITE,
        );
        p.image(
            id,
            image,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        if let Some(area) = self.crop {
            let factor = image.width() / pixels.x;
            let rect = Rect::from_min_size(
                image.min + area.origin().to_vec2() * factor,
                vec2(area.w as f32, area.h as f32) * factor,
            );
            for (a, b) in [
                (image.min, pos2(image.right(), rect.top())),
                (pos2(image.left(), rect.bottom()), image.max),
                (pos2(image.left(), rect.top()), rect.left_bottom()),
                (rect.right_top(), pos2(image.right(), rect.bottom())),
            ] {
                p.rect_filled(Rect::from_min_max(a, b), 0, Color32::from_black_alpha(148));
            }
            p.rect_stroke(
                rect,
                0,
                Stroke::new(3_f32, Color32::BLACK),
                StrokeKind::Inside,
            );
            p.rect_stroke(
                rect,
                0,
                Stroke::new(1.5_f32, Color32::WHITE),
                StrokeKind::Inside,
            );
        }
        action
    }

    fn pointer(
        &mut self,
        ui: &Ui,
        response: &Response,
        image: Rect,
        pixels: Vec2,
        tools: &mut Tools,
        space: bool,
    ) -> Option<Action> {
        let to_image = |pos: Pos2| {
            let offset = (pos - image.min) * (pixels / image.size());
            offset.clamp(Vec2::ZERO, pixels).to_pos2()
        };
        let events = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match *e {
                    Event::PointerMoved(pos) => Some((pos, None)),
                    Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        ..
                    } => Some((pos, Some((button, pressed)))),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        let mut changed = false;
        for (pos, button) in events {
            let point = to_image(pos);
            if let Some((button, true)) = button
                && self.drag.is_none()
                && response.contains_pointer()
                && response.rect.contains(pos)
            {
                if button == PointerButton::Middle
                    || (button == PointerButton::Primary && (tools.index == PAN || space))
                {
                    self.drag = Some(Gesture::Pan(button, pos));
                } else if button == PointerButton::Primary && image.contains(pos) {
                    if tools.index == CROP {
                        self.crop = None;
                        self.drag = Some(Gesture::Crop(point));
                    } else if tools.index == TEXT && tools.text.trim().is_empty() {
                        tools.focus_label = true;
                        ui.ctx().request_repaint();
                    } else {
                        self.drag = Some(Gesture::Draw(tools.annotation(point)));
                    }
                }
            }
            let Some(gesture) = &mut self.drag else {
                continue;
            };
            let active = match gesture {
                Gesture::Pan(button, last) => {
                    self.camera.pan += pos - *last;
                    *last = pos;
                    *button
                }
                Gesture::Crop(start) => {
                    self.crop = Area::clipped(
                        Rect::from_two_pos(*start, point),
                        (pixels.x as u32, pixels.y as u32),
                    );
                    PointerButton::Primary
                }
                Gesture::Draw(annotation) => {
                    match annotation {
                        Annotation::Ink(mark) => mark.extend(point),
                        Annotation::Label { at, .. } => *at = point,
                    }
                    changed = true;
                    PointerButton::Primary
                }
            };
            if button == Some((active, false))
                && let Some(Gesture::Draw(annotation)) = self.drag.take()
            {
                return Some(Action::Job(Job::Paint(annotation)));
            }
        }
        if self.dragging() && !ui.input(|i| i.focused && i.pointer.any_down()) {
            if self.cancel() {
                return Some(Action::Job(Job::Preview(None)));
            }
        } else if changed && let Some(Gesture::Draw(annotation)) = &self.drag {
            return Some(Action::Job(Job::Preview(Some(annotation.clone()))));
        }
        None
    }
}
