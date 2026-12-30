use crate::{
    board::{Content, Tile},
    feed::{Feed, Feeds},
    geometry::{Region, fit},
    source::{Key, Source},
};
use pulse_ui::{Palette, egui::*};
use std::{collections::HashMap, sync::Arc};

#[derive(Default)]
pub struct Pictures {
    feeds: Feeds,
    textures: HashMap<Key, TextureHandle>,
}

impl Pictures {
    pub fn update(&mut self, ctx: &Context, feeds: Feeds) {
        self.textures
            .retain(|k, _| feeds.get(k).and_then(Feed::image).is_some());
        for (&key, view) in &feeds {
            let Some(image) = view.image() else { continue };
            if self
                .get(key)
                .image()
                .is_some_and(|old| Arc::ptr_eq(&image.pixels, &old.pixels))
            {
                continue;
            }
            if let Some(handle) = self.textures.get_mut(&key) {
                handle.set(image.pixels.clone(), TextureOptions::LINEAR);
            } else {
                let handle =
                    ctx.load_texture("window", image.pixels.clone(), TextureOptions::LINEAR);
                self.textures.insert(key, handle);
            }
        }
        self.feeds = feeds;
    }

    pub fn get(&self, key: Key) -> &Feed {
        self.feeds.get(&key).unwrap_or(&Feed::Connecting)
    }

    pub fn paint(&self, ui: &Ui, bounds: Rect, key: Key, crop: Region) -> bool {
        let Some(frame) = self.get(key).image() else {
            return false;
        };
        let Some(crop) = crop.pixels(frame.window, false) else {
            return false;
        };
        let Some(uv) = crop.uv(frame.area) else {
            return false;
        };
        let rect = fit(bounds, [crop.w, crop.h]);
        ui.painter()
            .image(self.textures[&key].id(), rect, uv, Color32::WHITE);
        true
    }
}

pub struct Editor {
    pub source: Source,
    pub replace: Option<usize>,
    label: String,
    crop: Region,
    anchor: Option<Pos2>,
}

impl Editor {
    pub fn new(source: Source, replace: Option<usize>, existing: Option<&Tile>) -> Self {
        Self {
            label: existing
                .map(|tile| tile.label.clone())
                .unwrap_or_else(|| source.title.chars().take(80).collect()),
            crop: existing
                .and_then(Tile::window)
                .map_or(Region::FULL, |(_, crop)| crop),
            source,
            replace,
            anchor: None,
        }
    }

    pub fn tile(&self) -> Tile {
        Tile {
            label: self.label.clone(),
            place: Region::FULL,
            content: Content::Window {
                source: self.source.clone(),
                crop: self.crop,
            },
        }
    }

    pub fn show(&mut self, ctx: &Context, t: Palette, pictures: &Pictures) -> Option<bool> {
        let mut apply = false;
        let key = self.source.key;
        let view = pictures.get(key);
        let image = view.image().filter(|f| f.pixels.size == f.window);
        let modal = Modal::new("crop".into())
            .frame(pulse_ui::card(t))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 92.).min(900.));
                ui.horizontal(|ui| {
                    ui.label(pulse_ui::section("Tile name"));
                    ui.add(
                        TextEdit::singleline(&mut self.label)
                            .char_limit(80)
                            .desired_width(ui.available_width() - 10.),
                    );
                });
                ui.add(Label::new(pulse_ui::small(t, &self.source.title)).truncate());
                let size = vec2(
                    ui.available_width(),
                    (ctx.content_rect().height() - 278.).clamp(100., 570.),
                );
                let (bounds, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter().rect_filled(bounds, 6, t.base);
                let mut valid = false;
                if let Some(frame) = image {
                    let image = fit(bounds, frame.window);
                    let response = ui
                        .interact(image, "crop-gesture".into(), Sense::drag())
                        .on_hover_cursor(CursorIcon::Crosshair);
                    ui.painter().image(
                        pictures.textures[&key].id(),
                        image,
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                    if response.drag_started() {
                        self.anchor = ui.input(|i| i.pointer.press_origin());
                    }
                    if let (Some(start), Some(end)) = (self.anchor, response.interact_pointer_pos())
                        && let Some(region) = Region::selection(image, start, end)
                    {
                        self.crop = region;
                    }
                    if response.drag_stopped() {
                        self.anchor = None;
                    }
                    let area = self.crop.within(image);
                    for rect in [
                        Rect::from_min_max(image.min, pos2(image.right(), area.top())),
                        Rect::from_min_max(pos2(image.left(), area.bottom()), image.max),
                        Rect::from_min_max(pos2(image.left(), area.top()), area.left_bottom()),
                        Rect::from_min_max(area.right_top(), pos2(image.right(), area.bottom())),
                    ] {
                        ui.painter()
                            .rect_filled(rect, 0, Color32::from_black_alpha(155));
                    }
                    ui.painter().rect_stroke(
                        area,
                        0,
                        Stroke::new(2_f32, t.accent),
                        StrokeKind::Inside,
                    );
                    ui.horizontal(|ui| {
                        ui.label("Drag over the live image to select a region.");
                        if let Some(p) = self.crop.pixels(frame.window, false) {
                            valid = true;
                            pulse_ui::badge(
                                ui,
                                t,
                                &format!("{}, {}    {} × {} px", p.x, p.y, p.w, p.h),
                            );
                        } else {
                            ui.colored_label(t.warning, "Select a larger region");
                        }
                    });
                } else {
                    let text = if view.image().is_some() {
                        "Loading full window…"
                    } else {
                        view.label()
                    };
                    pulse_ui::text(
                        ui,
                        bounds.shrink(16.),
                        text,
                        pulse_ui::bold(15.),
                        t.sub,
                        Align::Center,
                    );
                }
                let mut cancel = false;
                ui.horizontal(|ui| {
                    if ui.button("Whole window").clicked() {
                        self.crop = Region::FULL;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let label = if self.replace.is_some() {
                            "Apply"
                        } else {
                            "Add tile"
                        };
                        ui.add_enabled_ui(valid && !self.label.trim().is_empty(), |ui| {
                            apply = pulse_ui::primary(ui, t, label).clicked();
                        });
                        cancel = ui.button("Cancel").clicked();
                    });
                });
                cancel
            });
        (apply || modal.inner || modal.should_close()).then_some(apply)
    }
}
