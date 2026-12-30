use crate::{feed::Targets, geometry::Region, source::Source, widget::Widget};
use serde::{Deserialize, Serialize};

pub const MAX_TILES: usize = 12;
pub const MAX_LAYOUTS: usize = 24;

// Preserve the original flat {source, crop, label, place} window format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Content {
    Window { source: Source, crop: Region },
    Widget { widget: Widget },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    #[serde(flatten)]
    pub content: Content,
    pub label: String,
    pub place: Region,
}

impl Tile {
    pub fn window(&self) -> Option<(&Source, Region)> {
        match &self.content {
            Content::Window { source, crop } => Some((source, *crop)),
            Content::Widget { .. } => None,
        }
    }

    fn valid(&self) -> bool {
        self.place.valid()
            && self.label.chars().count() <= 80
            && match &self.content {
                Content::Window { source, crop } => {
                    crop.valid()
                        && source.title.chars().count() <= 512
                        && source.app.chars().count() <= 1024
                }
                Content::Widget { widget } => !self.label.trim().is_empty() && widget.valid(),
            }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub name: String,
    pub tiles: Vec<Tile>,
    pub columns: Option<usize>,
    pub snap: bool,
}

impl Layout {
    pub fn new(name: String) -> Self {
        Self {
            name,
            tiles: vec![],
            columns: Some(0),
            snap: false,
        }
    }

    pub fn grid(&mut self, columns: usize) {
        self.columns = Some(columns);
        let n = self.tiles.len();
        for (i, tile) in self.tiles.iter_mut().enumerate() {
            tile.place = Region::cell(i, n, columns);
        }
    }

    pub fn targets(&self) -> Targets {
        self.tiles
            .iter()
            .filter_map(Tile::window)
            .map(|(source, crop)| (source.key, crop))
            .collect()
    }

    pub fn commit(&mut self, mut tile: Tile, replace: Option<usize>) -> usize {
        if let Some(i) = replace {
            tile.place = self.tiles[i].place;
            self.tiles[i] = tile;
            i
        } else {
            self.push(tile)
        }
    }

    pub fn push(&mut self, mut tile: Tile) -> usize {
        let i = self.tiles.len();
        let offset = 0.06 * (i % 8) as f32;
        tile.place = Region {
            left: offset,
            top: offset,
            right: offset + 0.5,
            bottom: offset + 0.5,
        };
        self.tiles.push(tile);
        if let Some(columns) = self.columns {
            self.grid(columns);
        }
        i
    }

    pub fn remove(&mut self, i: usize) {
        self.tiles.remove(i);
        if let Some(columns) = self.columns {
            self.grid(columns);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Book {
    version: u8,
    pub active: usize,
    pub layouts: Vec<Layout>,
}

impl Default for Book {
    fn default() -> Self {
        Self {
            version: 1,
            active: 0,
            layouts: vec![Layout::new("My dashboard".into())],
        }
    }
}

impl Book {
    pub fn current(&self) -> &Layout {
        &self.layouts[self.active]
    }
    pub fn current_mut(&mut self) -> &mut Layout {
        &mut self.layouts[self.active]
    }

    pub fn valid(&self) -> bool {
        self.version == 1
            && self.active < self.layouts.len()
            && self.layouts.len() <= MAX_LAYOUTS
            && self.layouts.iter().all(|l| {
                !l.name.trim().is_empty()
                    && l.name.chars().count() <= 48
                    && l.columns.is_none_or(|n| n <= 4)
                    && l.tiles.len() <= MAX_TILES
                    && l.tiles.iter().all(Tile::valid)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tile() -> Tile {
        let source = serde_json::from_str(
            r#"{
            "key":{"hwnd":123,"pid":456,"tid":789,"created":4075},
            "title":"Synthetic chart", "app":"chart.exe"
        }"#,
        )
        .unwrap();
        Tile {
            content: Content::Window {
                source,
                crop: Region {
                    left: 0.5,
                    ..Region::FULL
                },
            },
            label: "Sales".into(),
            place: Region::FULL,
        }
    }

    fn widget(value: serde_json::Value) -> Tile {
        let widget: Widget = serde_json::from_value(value).unwrap();
        Tile {
            label: widget.kind().into(),
            content: Content::Widget { widget },
            place: Region::FULL,
        }
    }

    #[test]
    fn legacy_layout_round_trips_and_mixed_tiles_keep_crop_and_custom_placement() {
        let legacy = json!({
            "version":1,"active":0,
            "layouts":[{"name":"Review", "snap":true,"columns":null,
                "tiles":[{"label":"Build",
                    "source":{"key":{"hwnd":123,"pid":456,"tid":789,"created":4075},
                              "title":"Build log","app":"sample.exe"},
                    "crop":{"left":0.25,"top":0.5,"right":0.75,"bottom":1.0},
                    "place":{"left":0.0,"top":0.0,"right":0.5,"bottom":0.5}
                }]
            }]
        });
        let mut book: Book = serde_json::from_value(legacy.clone()).unwrap();
        assert!(book.valid());
        assert_eq!(serde_json::to_value(&book).unwrap(), legacy);
        let original = book.current().tiles[0].clone();
        let board = book.current_mut();
        for value in [
            json!({"type":"Clock","utc":true,"twelve_hour":false,"seconds":true,"date":true}),
            json!({"type":"Countdown","seconds":90,"state":{"Paused":{"left_ms":56780}}}),
            json!({"type":"System","metric":"Both","capacity":true}),
            json!({"type":"Note","text":"# Demo\n**Ready**","size":18,"tone":"Green"}),
        ] {
            board.commit(widget(value), None);
        }
        let note = board.tiles.last_mut().unwrap();
        let place = note
            .place
            .drag(pulse_ui::egui::vec2(0.08, -0.05), true, true);
        note.place = place;
        board.commit(
            widget(json!({"type":"Note","text":"# End","size":20,"tone":"Accent"})),
            Some(4),
        );
        assert_eq!(board.tiles[4].place, place);
        assert_eq!(board.tiles[0], original);
        let mut restored: Book =
            serde_json::from_slice(&serde_json::to_vec(&book).unwrap()).unwrap();
        assert!(restored.valid());
        assert_eq!(restored, book);
        let board = restored.current_mut();
        board.grid(2);
        board.remove(0);
        assert!(board.targets().is_empty());
        assert_eq!(board.tiles[3].place, Region::cell(3, 4, 2));
    }

    #[test]
    fn mixing_a_widget_and_capture_identity_in_one_tile_is_rejected() {
        let mut mixed = serde_json::to_value(tile()).unwrap();
        mixed["widget"] = json!({"type":"Note","text":"Do not capture","size":18,"tone":"Normal"});
        assert!(serde_json::from_value::<Tile>(mixed).is_err());
    }

    #[test]
    fn curtain_stops_even_a_full_crop_preview_and_widgets_never_request_frames() {
        use crate::{dashboard::Dashboard, editor::Editor};
        let mut board = Layout::new("Live".into());
        board.push(tile());
        board.push(widget(
            json!({"type":"System","metric":"Cpu","capacity":false}),
        ));
        let mut dashboard = Dashboard::default();
        let (source, crop) = board.tiles[0].window().unwrap();
        let editor = Editor::new(source.clone(), Some(0), Some(&board.tiles[0]));
        assert_eq!(
            dashboard.targets(&board, true, None),
            vec![(source.key, crop)]
        );
        assert!(dashboard.targets(&board, false, None).is_empty());
        dashboard.paused = true;
        assert_eq!(
            dashboard.targets(&board, true, Some(&editor)),
            vec![(source.key, Region::FULL)]
        );
        dashboard.hidden = true;
        assert!(dashboard.targets(&board, true, Some(&editor)).is_empty());
        dashboard.paused = false;
        assert!(dashboard.targets(&board, true, Some(&editor)).is_empty());
    }

    #[test]
    fn countdown_buttons_control_only_their_tile_without_moving_the_grid() {
        use crate::{dashboard::Dashboard, editor::Pictures};
        use pulse_ui::egui::*;

        let ctx = Context::default();
        let t = pulse_ui::Palette::new(false, "Mosaic");
        pulse_ui::fonts(&ctx);
        t.apply(&ctx, false);
        let mut book = Book::default();
        let timer =
            widget(json!({"type":"Countdown","seconds":60,"state":{"Paused":{"left_ms":60000}}}));
        book.current_mut().push(timer.clone());
        book.current_mut().push(timer);
        let original = book.clone();
        let mut dashboard = Dashboard::default();
        let mut frame = |book: &mut Book, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760., 540.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    pulse_ui::body(t).show(ctx, |ui| {
                        dashboard.show(ui, t, book, &Pictures::default(), true);
                    });
                },
            )
        };
        for label in ["Start", "Reset"] {
            let output = frame(&mut book, vec![]);
            let rect = ctx.read_response(Id::new(("tile", 1usize))).unwrap().rect;
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    Shape::Text(text) if text.galley.text() == label && rect.contains(text.pos) => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap();
            for pressed in [true, false] {
                frame(
                    &mut book,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            assert_eq!(book.current().tiles[0], original.current().tiles[0]);
            assert_eq!(book.current().columns, Some(0));
            if label == "Start" {
                assert_ne!(book.current().tiles[1], original.current().tiles[1]);
            }
        }
        assert_eq!(book, original);
    }

    #[test]
    fn restoring_multiple_regions_preserves_crops_and_manual_placement() {
        let mut book = Book::default();
        let layout = book.current_mut();
        layout.push(tile());
        layout.push(tile());
        assert_eq!(layout.tiles[0].place.right, 0.5);
        layout.columns = None;
        if let Content::Window { crop, .. } = &mut layout.tiles[0].content {
            crop.left = 0.25;
        }
        let custom = layout.tiles[0].place;
        layout.remove(1);
        layout.push(tile());
        let restored: Book = serde_json::from_slice(&serde_json::to_vec(&book).unwrap()).unwrap();
        assert!(restored.valid());
        let tiles = &restored.current().tiles;
        assert_eq!(tiles[0].place, custom);
        let (a, a_crop) = tiles[0].window().unwrap();
        let (b, b_crop) = tiles[1].window().unwrap();
        assert_eq!(a.key, b.key);
        assert_ne!(a_crop, b_crop);
        assert_eq!(restored, book);
    }

    #[test]
    fn rejects_corrupt_state_instead_of_showing_full_window() {
        let mut book = Book::default();
        book.current_mut().push(tile());
        if let Content::Window { crop, .. } = &mut book.current_mut().tiles[0].content {
            crop.right = 0.;
        }
        assert!(!book.valid());
        book.current_mut().tiles.clear();
        book.active = 8;
        assert!(!book.valid());
    }

    #[test]
    fn pointer_grip_resizes_and_body_moves_without_touching_source_crop() {
        use crate::{dashboard::Dashboard, editor::Pictures};
        use pulse_ui::egui::*;
        let ctx = Context::default();
        let t = pulse_ui::Palette::new(false, "Mosaic");
        pulse_ui::fonts(&ctx);
        t.apply(&ctx, false);
        let mut book = Book::default();
        book.current_mut().push(tile());
        let mut dashboard = Dashboard::default();
        let mut frame = |book: &mut Book, events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760., 540.))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                pulse_ui::body(t).show(ctx, |ui| {
                    dashboard.show(ui, t, book, &Pictures::default(), true);
                });
            });
            ctx.read_response(Id::new(("tile", 0usize))).unwrap().rect
        };
        let mut rect = frame(&mut book, vec![]);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for (resize, delta) in [(true, vec2(-145., -91.)), (false, vec2(63., 40.))] {
            let start = if resize {
                rect.max - vec2(7., 7.)
            } else {
                rect.center()
            };
            frame(
                &mut book,
                vec![Event::PointerMoved(start), button(start, true)],
            );
            frame(&mut book, vec![Event::PointerMoved(start + delta)]);
            rect = frame(&mut book, vec![button(start + delta, false)]);
        }
        let moved = &book.current().tiles[0];
        assert!(moved.place.left > 0. && moved.place.top > 0.);
        assert!(moved.place.right < 1. && moved.place.bottom < 1.);
        assert_eq!(moved.window(), tile().window());
        assert_eq!(book.current().columns, None);
    }
}
