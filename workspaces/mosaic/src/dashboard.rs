use crate::{
    board::{Book, Content, Layout as Board, MAX_TILES},
    editor::{Editor, Pictures},
    feed::{Feed, Targets},
    geometry::Region,
    widget::{Monitor, Widget},
};
use pulse_ui::{Palette, egui::*};

#[derive(Clone, Copy)]
pub enum Action {
    Add,
    AddWidget,
    Edit(usize),
    Reconnect(usize),
    Duplicate(usize),
    Focus(usize),
    Remove(usize),
}

struct Drag {
    index: usize,
    origin: Pos2,
    initial: Region,
    resize: bool,
}

#[derive(Default)]
pub struct Dashboard {
    pub selected: Option<usize>,
    pub paused: bool,
    pub hidden: bool,
    monitor: Monitor,
    drag: Option<Drag>,
}

impl Dashboard {
    pub fn targets(&self, board: &Board, active: bool, editor: Option<&Editor>) -> Targets {
        if self.hidden {
            return Targets::new();
        }
        let mut targets = if active && !self.paused {
            board.targets()
        } else {
            Targets::new()
        };
        if let Some(editor) = editor {
            targets.push((editor.source.key, Region::FULL));
        }
        targets
    }

    pub fn select(&mut self, index: Option<usize>) {
        self.selected = index;
        self.drag = None;
    }

    fn shortcuts(&mut self, ctx: &Context, board: &mut Board) -> Option<Action> {
        if ctx.wants_keyboard_input() {
            return None;
        }
        ctx.input_mut(|i| {
            if board.tiles.len() < MAX_TILES {
                if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::N) {
                    return Some(Action::AddWidget);
                }
                if i.consume_key(Modifiers::CTRL, Key::N) {
                    return Some(Action::Add);
                }
            }
            if i.consume_key(Modifiers::CTRL, Key::G) {
                board.grid(0);
            }
            let n = self.selected?;
            if i.consume_key(Modifiers::NONE, Key::Delete) {
                return Some(Action::Remove(n));
            }
            if i.consume_key(Modifiers::NONE, Key::Enter) {
                return Some(Action::Edit(n));
            }
            if i.consume_key(Modifiers::CTRL, Key::D) && board.tiles.len() < MAX_TILES {
                return Some(Action::Duplicate(n));
            }
            for (key, step) in [
                (Key::ArrowLeft, vec2(-1., 0.)),
                (Key::ArrowRight, vec2(1., 0.)),
                (Key::ArrowUp, vec2(0., -1.)),
                (Key::ArrowDown, vec2(0., 1.)),
            ] {
                let resize = i.consume_key(Modifiers::SHIFT, key);
                if resize || i.consume_key(Modifiers::NONE, key) {
                    let tile = &mut board.tiles[n];
                    tile.place = tile.place.drag(
                        step * if board.snap { 0.05 } else { 0.01 },
                        resize,
                        board.snap,
                    );
                    board.columns = None;
                }
            }
            None
        })
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        t: Palette,
        book: &mut Book,
        pictures: &Pictures,
        shortcuts: bool,
    ) -> Option<Action> {
        let mut action = if shortcuts {
            self.shortcuts(ui.ctx(), book.current_mut())
        } else {
            None
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 8.;
            if ui.available_width() < 710. {
                ui.label(pulse_ui::section("Dashboard"));
            } else {
                ui.heading("Dashboard");
            }
            let old = book.active;
            ComboBox::from_id_salt("layout")
                .width((ui.available_width() - 420.).clamp(104., 190.))
                .selected_text(&book.current().name)
                .truncate()
                .show_ui(ui, |ui| {
                    for (i, layout) in book.layouts.iter().enumerate() {
                        ui.selectable_value(&mut book.active, i, &layout.name);
                    }
                });
            if old != book.active {
                action = None;
                self.select((!book.current().tiles.is_empty()).then_some(0));
            }
            let board = book.current_mut();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(board.tiles.len() < MAX_TILES, |ui| {
                    if pulse_ui::primary(ui, t, "+ Window")
                        .on_hover_text("Ctrl+N")
                        .clicked()
                    {
                        action = Some(Action::Add);
                    }
                    if ui
                        .button("+ Widget")
                        .on_hover_text("Ctrl+Shift+N")
                        .clicked()
                    {
                        action = Some(Action::AddWidget);
                    }
                });
                if ui
                    .button("Hide")
                    .on_hover_text("Privacy curtain: hide everything and stop capture  (Ctrl+H)")
                    .clicked()
                {
                    self.hidden = true;
                    ui.ctx().request_repaint();
                }
                if ui
                    .add_enabled(
                        self.paused || board.tiles.iter().any(|tile| tile.window().is_some()),
                        Button::new(if self.paused { "Resume" } else { "Pause" }),
                    )
                    .on_hover_text("Pause dashboard window feeds only. Widgets keep running.")
                    .clicked()
                {
                    self.paused = !self.paused;
                }
                ui.menu_button("Grid", |ui| {
                    for (n, text) in [
                        "Automatic   Ctrl+G",
                        "1 column",
                        "2 columns",
                        "3 columns",
                        "4 columns",
                    ]
                    .iter()
                    .enumerate()
                    {
                        if ui
                            .selectable_label(board.columns == Some(n), *text)
                            .clicked()
                        {
                            board.grid(n);
                            ui.close();
                        }
                    }
                });
            });
        });
        if self.hidden {
            return None;
        }
        let layout_id = book.active;
        let board = book.current_mut();
        if board.tiles.is_empty() {
            ui.add_space(42.);
            pulse_ui::empty(
                ui,
                t,
                "\u{e80a}",
                "Build a live dashboard",
                "Crop a window or add a countdown, clock, system meter or styled note. Widgets work without capturing any windows.",
            );
            ui.vertical_centered(|ui| {
                if pulse_ui::primary(ui, t, "Choose a window").clicked() {
                    action = Some(Action::Add);
                }
                if ui.button("Add a widget").clicked() {
                    action = Some(Action::AddWidget);
                }
            });
            return action;
        }

        ui.horizontal(|ui| {
            let label = self
                .selected
                .map_or("Select a tile", |i| board.tiles[i].label.as_str());
            ComboBox::from_id_salt("tile")
                .width((ui.available_width() - 441.).clamp(128., 300.))
                .selected_text(label)
                .truncate()
                .show_ui(ui, |ui| {
                    for (i, tile) in board.tiles.iter().enumerate() {
                        ui.selectable_value(
                            &mut self.selected,
                            Some(i),
                            format!("{}  ·  {}", i + 1, tile.label),
                        );
                    }
                });
            ui.add_enabled_ui(self.selected.is_some(), |ui| {
                let i = self.selected.unwrap_or(0);
                let window = board.tiles[i].window().is_some();
                if ui
                    .button(if window { "Crop" } else { "Edit" })
                    .on_hover_text("Edit the selected tile  (Enter)")
                    .clicked()
                {
                    action = Some(Action::Edit(i));
                }
                match &mut board.tiles[i].content {
                    Content::Window { .. } => {
                        if ui
                            .button("Reconnect")
                            .on_hover_text("Choose a replacement window")
                            .clicked()
                        {
                            action = Some(Action::Reconnect(i));
                        }
                        if pulse_ui::glyph_button(ui, "\u{e8a1}", "Activate source").clicked() {
                            action = Some(Action::Focus(i));
                        }
                    }
                    Content::Widget {
                        widget: Widget::Countdown(timer),
                    } => timer.controls(ui),
                    Content::Widget { .. } => {}
                }
                ui.add_enabled_ui(board.tiles.len() < MAX_TILES, |ui| {
                    if pulse_ui::glyph_button(ui, "\u{e8a7}", "Duplicate tile  (Ctrl+D)").clicked()
                    {
                        action = Some(Action::Duplicate(i));
                    }
                });
                if pulse_ui::glyph_button(ui, "\u{e74d}", "Remove tile  (Delete)").clicked() {
                    action = Some(Action::Remove(i));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.checkbox(&mut board.snap, "Snap")
                    .on_hover_text("Align to a 5% grid");
            });
        });
        let size = vec2(
            ui.available_width(),
            (ui.available_height() - 31.).max(100.),
        );
        let (canvas, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(canvas, 10, t.surface);
        if self.drag.is_some() && board.snap {
            for i in 1..20 {
                let at = canvas.min + canvas.size() * (i as f32 / 20.);
                ui.painter()
                    .vline(at.x, canvas.y_range(), Stroke::new(1_f32, t.line));
                ui.painter()
                    .hline(canvas.x_range(), at.y, Stroke::new(1_f32, t.line));
            }
        }
        let count = board.tiles.len();
        let mut reorder = None;
        for (i, tile) in board.tiles.iter_mut().enumerate() {
            let window = tile.window().is_some();
            let bounds = tile.place.within(canvas).shrink(3.);
            let response = ui.interact(bounds, Id::new(("tile", i)), Sense::click_and_drag());
            let grip = Rect::from_min_max(bounds.max - vec2(24., 24.), bounds.max);
            let over_grip = response.hover_pos().is_some_and(|p| grip.contains(p));
            let response = response.on_hover_cursor(if over_grip {
                CursorIcon::ResizeNwSe
            } else {
                CursorIcon::Grab
            });
            if response.clicked() || response.secondary_clicked() || response.drag_started() {
                self.selected = Some(i);
            }
            if response.double_clicked() {
                action = Some(if window {
                    Action::Focus(i)
                } else {
                    Action::Edit(i)
                });
            }
            if response.drag_started()
                && let Some(origin) = ui.input(|input| input.pointer.press_origin())
            {
                self.drag = Some(Drag {
                    index: i,
                    origin,
                    initial: tile.place,
                    resize: grip.contains(origin),
                });
            }
            if let Some(drag) = &self.drag
                && drag.index == i
                && let Some(p) = response.interact_pointer_pos()
            {
                tile.place =
                    drag.initial
                        .drag((p - drag.origin) / canvas.size(), drag.resize, board.snap);
                board.columns = None;
            }
            if response.drag_stopped() {
                self.drag = None;
            }
            response.context_menu(|ui| {
                for (label, command) in [
                    ("Activate source", Action::Focus(i)),
                    (
                        if window {
                            "Edit crop and name"
                        } else {
                            "Edit widget"
                        },
                        Action::Edit(i),
                    ),
                    ("Connect another window", Action::Reconnect(i)),
                    ("Duplicate tile", Action::Duplicate(i)),
                    ("Remove tile…", Action::Remove(i)),
                ] {
                    if !window && matches!(command, Action::Focus(_) | Action::Reconnect(_)) {
                        continue;
                    }
                    let enabled = !matches!(command, Action::Duplicate(_)) || count < MAX_TILES;
                    if ui.add_enabled(enabled, Button::new(label)).clicked() {
                        action = Some(command);
                        ui.close();
                    }
                }
                ui.separator();
                for (label, slot) in [("Bring to front", count - 1), ("Send to back", 0)] {
                    if ui.button(label).clicked() {
                        reorder = Some((i, slot));
                        ui.close();
                    }
                }
            });
            let r = tile.place.within(canvas).shrink(3.);
            let painter = ui.painter().with_clip_rect(r);
            let selected = self.selected == Some(i);
            let edge = if selected { t.accent } else { t.line };
            painter.rect_filled(r, 8, t.panel);
            let mut content = r.shrink(3.);
            if r.height() > 62. && r.width() > 70. {
                let bar = Rect::from_min_size(r.min, vec2(r.width(), 29.));
                let dot = match tile.window() {
                    Some((source, _))
                        if !self.paused && matches!(pictures.get(source.key), Feed::Live(_)) =>
                    {
                        t.accent
                    }
                    Some(_) => t.warning,
                    None => t.series[0],
                };
                painter.circle_filled(bar.left_center() + vec2(13., 0.), 3.5, dot);
                pulse_ui::text(
                    ui,
                    bar.shrink2(vec2(23., 0.)),
                    &tile.label,
                    pulse_ui::bold(13.),
                    t.ink,
                    Align::Min,
                );
                content.min.y = bar.bottom();
            }
            match &mut tile.content {
                Content::Window { source, crop } => {
                    let feed = pictures.get(source.key);
                    let status = if self.paused { "Paused" } else { feed.label() };
                    response.on_hover_text(format!("{}\n{}\n{}", source.title, source.app, status));
                    painter.rect_filled(content, 4, Color32::BLACK);
                    if self.paused || !pictures.paint(ui, content, source.key, *crop) {
                        let message = if !self.paused && matches!(feed, Feed::Live(_)) {
                            "Adjust crop"
                        } else {
                            status
                        };
                        pulse_ui::text(
                            ui,
                            content.shrink(4.),
                            message,
                            pulse_ui::bold(13.),
                            Color32::WHITE,
                            Align::Center,
                        );
                    }
                }
                Content::Widget { widget } => {
                    response.on_hover_text(format!("{}  ·  Double-click to edit", widget.kind()));
                    painter.rect_filled(content, 4, t.base);
                    let rect = content.shrink(6.);
                    if rect.width() > 24. && rect.height() > 12. {
                        let mut child = ui.new_child(
                            UiBuilder::new()
                                .id_salt(("widget", layout_id, i))
                                .max_rect(rect),
                        );
                        child.set_clip_rect(child.clip_rect().intersect(rect));
                        widget.show(&mut child, t, &mut self.monitor);
                    }
                }
            }
            painter.rect_stroke(
                r,
                8,
                Stroke::new(if selected { 2_f32 } else { 1. }, edge),
                StrokeKind::Inside,
            );
            painter.rect_filled(
                Rect::from_min_max(r.max - vec2(18., 18.), r.max),
                5,
                t.panel,
            );
            for s in [8., 13.] {
                painter.line_segment(
                    [r.max - vec2(s, 4.), r.max - vec2(4., s)],
                    Stroke::new(1.5_f32, if selected { t.accent } else { t.sub }),
                );
            }
        }
        if let Some((from, to)) = reorder {
            let tile = board.tiles.remove(from);
            board.tiles.insert(to, tile);
            self.select(Some(to));
        }
        ui.add(Label::new(pulse_ui::small(t, format!("{count} / {MAX_TILES} tiles  ·  Drag to move  ·  Pull a corner to resize  ·  Double-click to activate a window or edit a widget"))).truncate());
        action
    }
}
