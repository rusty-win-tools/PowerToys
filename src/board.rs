use crate::{
    desktop::{self, Desktop, Display, Session, State, TILES, WindowId},
    native::{self, Windows},
};
use pulse_ui::{Latest, Palette, Shell, egui::*};
use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

struct Snapshot {
    windows: Result<Vec<desktop::Window>, String>,
    displays: Result<Vec<Display>, String>,
}

pub struct Board {
    session: Session<Windows>,
    inbox: Arc<Latest<Snapshot>>,
    busy: bool,
    refresh_at: Option<Instant>,
    windows: Vec<desktop::Window>,
    displays: Vec<Display>,
    problem: Option<String>,
    filter: String,
    selection: Option<WindowId>,
    screen: usize,
    preset: usize,
    inset: i32,
}

impl Board {
    pub fn new(ctx: &Context) -> Self {
        Self {
            session: Session::new(Windows),
            inbox: Latest::new(ctx),
            busy: false,
            refresh_at: Some(Instant::now()),
            windows: Vec::new(),
            displays: Vec::new(),
            problem: None,
            filter: String::new(),
            selection: None,
            screen: 0,
            preset: 0,
            inset: 0,
        }
    }

    pub fn release_for_exit(&mut self) -> Result<(), String> {
        self.session.release_all()
    }

    pub fn toggle_foreground(&mut self, handle: isize) -> Result<&'static str, String> {
        let id = Windows
            .identity(handle)
            .ok_or("Choose another desktop window first.")?;
        let active = self.session.pins.contains(&id);
        if active {
            self.session.release(id)?;
        } else {
            self.session.pin(id)?;
        }
        self.selection = Some(id);
        self.refresh_at = Some(Instant::now() + Duration::from_millis(250));
        Ok(if active {
            "Pin released."
        } else {
            "Window pinned until released or Power Toys closes."
        })
    }
    fn refresh(&mut self) {
        if self.busy {
            return;
        }
        self.refresh_at = None;
        let slot = self.inbox.clone();
        match thread::Builder::new()
            .name("Window list".into())
            .spawn(move || {
                slot.post(Snapshot {
                    windows: native::windows(),
                    displays: Windows.displays(),
                });
            }) {
            Ok(_) => self.busy = true,
            Err(e) => self.problem = Some(format!("Can't refresh: {e}")),
        }
    }

    fn receive(&mut self, ctx: &Context) {
        if let Some(snapshot) = self.inbox.take() {
            self.busy = false;
            self.problem = None;
            let screen = self.displays.get(self.screen).copied();
            self.displays = snapshot.displays.unwrap_or_else(|e| {
                self.problem = Some(e);
                vec![]
            });
            self.screen = self
                .displays
                .iter()
                .position(|d| Some(*d) == screen)
                .unwrap_or(0);
            self.windows = snapshot.windows.unwrap_or_else(|e| {
                self.problem = Some(e);
                vec![]
            });
            if !self.windows.iter().any(|w| Some(w.id) == self.selection) {
                self.selection = None;
            }
        }
        if let Some(at) = self.refresh_at {
            if at <= Instant::now() {
                self.refresh();
            } else {
                ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
            }
        }
    }

    fn feedback(&mut self, shell: &mut Shell, result: Result<(), String>, ok: &str) {
        shell.notice(result.err().unwrap_or_else(|| ok.into()));
        // Give the receiving app time to process its nonblocking SetWindowPos request.
        self.refresh_at = Some(Instant::now() + Duration::from_millis(250));
    }

    pub fn zones(&mut self, ui: &mut Ui, shell: &mut Shell, editor: &mut crate::zones::Editor) {
        self.receive(ui.ctx());
        if self.busy {
            ui.spinner();
        } else if ui.button("Refresh windows and displays   F5").clicked()
            || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5))
        {
            self.refresh();
        }
        if let Some(error) = &self.problem {
            ui.colored_label(shell.t.warning, error);
        }
        ui.add_enabled_ui(!self.busy, |ui| {
            editor.show(ui, shell, &self.session, &self.displays, &self.windows);
        });
    }

    pub fn show(&mut self, ui: &mut Ui, shell: &mut Shell) {
        let t = shell.t;
        self.receive(ui.ctx());
        let ready = !self.busy && self.refresh_at.is_none();
        pulse_ui::header(ui, "Window board", |ui| {
            if ui
                .add_enabled(!self.busy, Button::new("Refresh   F5"))
                .clicked()
                || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5))
            {
                self.refresh();
            }
            if !self.session.pins.is_empty()
                && ui
                    .button(format!("Release all ({})", self.session.pins.len()))
                    .clicked()
            {
                let result = self.session.release_all();
                self.feedback(shell, result, "All temporary pins released.");
            }
        });
        if let Some(error) = &self.problem {
            ui.colored_label(t.danger, error);
        } else {
            ui.label(pulse_ui::small(
                t,
                "Pins lift when you exit. Placements stay until you move or undo them.",
            ));
        }
        let height = (ui.ctx().content_rect().height() - 310.).clamp(210., 640.);
        pulse_ui::card_row(ui, t, 2, |cols| {
            cols[0].scope(|ui| self.list(ui, t, height));
            cols[1].scope(|ui| {
                ui.spacing_mut().item_spacing.y = 7.;
                let chosen = self
                    .windows
                    .iter()
                    .find(|w| Some(w.id) == self.selection)
                    .cloned();
                if let Some(w) = &chosen {
                    let pinned = self.session.pins.contains(&w.id);
                    ui.horizontal(|ui| {
                        let name = if pinned {
                            "Release pin"
                        } else if w.top {
                            "Already on top"
                        } else {
                            "Keep on top"
                        };
                        if ui
                            .add_enabled(ready && (pinned || !w.top), Button::new(name))
                            .clicked()
                        {
                            let (result, status) = if pinned {
                                (self.session.release(w.id), "Pin released.")
                            } else {
                                (self.session.pin(w.id), "Temporary pin requested.")
                            };
                            self.feedback(shell, result, status);
                        }
                        ui.add(
                            Label::new(RichText::new(&w.title).font(pulse_ui::bold(15.)))
                                .truncate(),
                        )
                        .on_hover_text(&w.title);
                    });
                    if w.state != State::Normal {
                        ui.colored_label(t.warning, "Restore this window and refresh to move it.");
                    }
                } else {
                    ui.add_sized(
                        [ui.available_width(), 36.],
                        Label::new(pulse_ui::section("Choose a window on the left")),
                    );
                }
                if let Some(display) = self.displays.get(self.screen) {
                    ComboBox::from_id_salt("display")
                        .width(ui.available_width())
                        .selected_text(display_name(self.screen, *display))
                        .truncate()
                        .show_ui(ui, |ui| {
                            for (i, d) in self.displays.iter().enumerate() {
                                ui.selectable_value(&mut self.screen, i, display_name(i, *d));
                            }
                        });
                    self.map(ui, t, (height - 125.).clamp(90., 230.));
                    ComboBox::from_id_salt("tile")
                        .width(ui.available_width())
                        .selected_text(format!("Layout   ·   {}", TILES[self.preset].0))
                        .show_ui(ui, |ui| {
                            for (i, (name, _)) in TILES.iter().enumerate() {
                                ui.selectable_value(&mut self.preset, i, *name);
                            }
                        });
                    ui.spacing_mut().slider_width = (ui.available_width() - 145.).max(80.);
                    ui.add(
                        Slider::new(&mut self.inset, 0..=32)
                            .suffix(" px")
                            .text("Inset"),
                    );
                    let display = self.displays[self.screen];
                    let r = desktop::tile(display.work, self.preset, self.inset);
                    ui.label(pulse_ui::small(
                        t,
                        format!("{} px     ·     x {}    y {}", r.size(), r.x, r.y),
                    ));
                } else {
                    ui.label(pulse_ui::small(t, "Waiting for a display work area."));
                }
                ui.horizontal(|ui| {
                    let movable = ready
                        && !self.displays.is_empty()
                        && chosen.as_ref().is_some_and(|w| w.state == State::Normal);
                    if ui
                        .add_enabled_ui(movable, |ui| pulse_ui::primary(ui, t, "Place window"))
                        .inner
                        .clicked()
                        && let Some(w) = &chosen
                    {
                        let result = self.session.arrange(
                            w.id,
                            self.displays[self.screen],
                            self.preset,
                            self.inset,
                        );
                        self.feedback(
                            shell,
                            result,
                            "Placement requested. Some apps adjust their size.",
                        );
                    }
                    let undo = self.session.previous.as_ref();
                    let button = ui.add_enabled(ready && undo.is_some(), Button::new("Undo move"));
                    if let Some(last) = undo
                        && button
                            .on_hover_text(format!(
                                "Restore {} to {} px",
                                last.title,
                                last.bounds.size()
                            ))
                            .clicked()
                    {
                        let result = self.session.undo();
                        self.feedback(shell, result, "Previous placement requested.");
                    }
                });
                if let Some(previous) = &self.session.previous {
                    ui.add(
                        Label::new(pulse_ui::small(t, format!("Last move: {}", previous.title)))
                            .truncate(),
                    );
                }
            });
        });
        if self.refresh_at.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
    }

    fn list(&mut self, ui: &mut Ui, t: Palette, height: f32) {
        ui.horizontal(|ui| {
            ui.label(pulse_ui::section("Open windows"));
            if self.busy {
                ui.spinner();
            } else {
                pulse_ui::badge(ui, t, &self.windows.len().to_string());
            }
        });
        ui.horizontal(|ui| {
            pulse_ui::search(
                ui,
                &mut self.filter,
                "Find a title   Ctrl+F",
                ui.available_width() - 68.,
            );
            if pulse_ui::glyph_button(ui, "\u{e711}", "Clear search").clicked() {
                self.filter.clear();
            }
        });
        let mut filter = pulse_ui::TextFilter::new(self.filter.trim());
        let matches = self
            .windows
            .iter()
            .filter(|w| filter.matches(&w.title))
            .collect::<Vec<_>>();
        if !matches.iter().any(|w| Some(w.id) == self.selection) {
            self.selection = None;
        }
        if matches.is_empty() && !self.busy {
            ui.label(if self.windows.is_empty() {
                "Open another desktop app, then refresh."
            } else {
                "No matching titles. Try a shorter search."
            });
        }
        ScrollArea::vertical()
            .id_salt("titles")
            .max_height(height)
            .auto_shrink([false, true])
            .show_rows(ui, 62., matches.len(), |ui, rows| {
                for w in &matches[rows] {
                    let size = match w.state {
                        State::Minimized => "Minimized".into(),
                        State::Maximized => "Maximized".into(),
                        State::Normal => w.bounds.size(),
                    };
                    let pin = if self.session.pins.contains(&w.id) {
                        if w.top {
                            "  ·  Pinned"
                        } else {
                            "  ·  Pin pending"
                        }
                    } else if w.top {
                        "  ·  On top"
                    } else {
                        ""
                    };
                    let detail = format!("PID {}  ·  {size}{pin}", w.id.process);
                    if pulse_ui::item(ui, t, &w.title, &detail, Some(w.id) == self.selection)
                        .on_hover_text(&w.title)
                        .clicked()
                    {
                        self.selection = Some(w.id);
                        if let Some(index) =
                            self.displays.iter().position(|d| d.work.overlaps(w.bounds))
                        {
                            self.screen = index;
                        }
                    }
                }
            });
    }

    fn map(&mut self, ui: &mut Ui, t: Palette, height: f32) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, 9, t.base);
        let px = |b: desktop::Bounds| {
            Rect::from_min_size(pos2(b.x as f32, b.y as f32), vec2(b.w as f32, b.h as f32))
        };
        let all = self
            .displays
            .iter()
            .fold(Rect::NOTHING, |r, d| r.union(px(d.work)));
        let size = rect.shrink(9.).size();
        let scale = (size.x / all.width()).min(size.y / all.height());
        let project = |r: Rect| {
            Rect::from_center_size(
                rect.center() + (r.center() - all.center()) * scale,
                r.size() * scale,
            )
        };
        for (i, d) in self.displays.iter().enumerate() {
            let area = project(px(d.work));
            let button = ui.interact(area, ui.id().with(("screen", i)), Sense::click());
            button.widget_info(|| {
                WidgetInfo::selected(
                    WidgetType::SelectableLabel,
                    ui.is_enabled(),
                    i == self.screen,
                    display_name(i, *d),
                )
            });
            if button.clicked() {
                self.screen = i;
            }
            let selected = i == self.screen;
            let edge = if selected || button.hovered() || button.has_focus() {
                t.accent
            } else {
                t.sub
            };
            p.rect_filled(area, 4, t.surface);
            if selected {
                let target = project(px(desktop::tile(d.work, self.preset, self.inset)));
                p.rect_filled(target, 3, t.accent.gamma_multiply(0.38));
                p.rect_stroke(
                    target,
                    3,
                    Stroke::new(1.5_f32, t.accent),
                    StrokeKind::Inside,
                );
            }
            p.rect_stroke(area, 4, Stroke::new(1_f32, edge), StrokeKind::Inside);
            if area.width().min(area.height()) >= 20. {
                p.text(
                    area.center(),
                    Align2::CENTER_CENTER,
                    i + 1,
                    pulse_ui::bold(15.),
                    t.ink,
                );
            }
            button
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(display_name(i, *d));
        }
    }
}

fn display_name(i: usize, display: Display) -> String {
    let primary = if display.primary { " · Primary" } else { "" };
    format!("Display {}{primary} · {} px", i + 1, display.work.size())
}
