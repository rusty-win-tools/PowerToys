mod document;
mod pixels;
mod product;
mod studio;
mod view;
mod worker;

#[cfg(test)]
mod tests;

use document::{Status, Transform};
use pulse_ui::{Palette, Shell, eframe, egui::*};
use rfd::FileDialog;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use studio::Studio;
use view::{STUDIO, Surface, TOOLS, Tools};
use worker::{Job, Source, Worker};

pub fn open() {
    pulse_ui::run("Canvas", |cc, mut shell| {
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let mut app = Canvas {
            studio: Studio::new(&mut shell),
            shell,
            worker: Worker::start(cc.egui_ctx.clone()),
            surface: Surface::default(),
            status: Status::default(),
            tools: Tools::default(),
            dialog: None,
            exiting: false,
        };
        if let Some(path) = std::env::args_os().nth(3) {
            app.submit(&cc.egui_ctx, Job::Load(Source::File(path.into())));
        }
        app
    });
}

enum Action {
    Job(Job),
    Open,
    Save,
    Resize,
    Fit,
    Actual,
    Close,
}

enum Dialog {
    Discard(Action),
    Replace(PathBuf),
    Export(PathBuf),
    Exported(product::Report),
    Resize { w: u32, h: u32, linked: bool },
    Error(String),
}

struct Canvas {
    shell: Shell,
    worker: Worker,
    surface: Surface,
    status: Status,
    tools: Tools,
    studio: Studio,
    dialog: Option<Dialog>,
    exiting: bool,
}

impl Canvas {
    fn submit(&mut self, ctx: &Context, job: Job) {
        self.worker
            .submit(job, ctx.input(|i| i.max_texture_side as u32));
        ctx.request_repaint();
    }

    fn cancel(&mut self, ctx: &Context) {
        if self.surface.cancel() {
            self.submit(ctx, Job::Preview(None));
        }
    }

    fn execute(&mut self, ctx: &Context, frame: &eframe::Frame, action: Action, confirmed: bool) {
        if !matches!(action, Action::Job(Job::Preview(_))) {
            self.cancel(ctx);
        }
        if !confirmed
            && self.status.dirty
            && matches!(
                action,
                Action::Open | Action::Job(Job::Load(_)) | Action::Close
            )
        {
            self.dialog = Some(Dialog::Discard(action));
            return;
        }
        let job = match action {
            Action::Job(job) => job,
            Action::Open => Job::Load(Source::Choose(
                FileDialog::new()
                    .set_parent(frame)
                    .add_filter("Pictures", &["png", "jpg", "jpeg", "bmp", "webp"]),
            )),
            Action::Save => {
                let stem = Path::new(&self.status.name)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                Job::Save(
                    FileDialog::new()
                        .set_parent(frame)
                        .set_title("Save flattened image")
                        .add_filter("PNG image", &["png"])
                        .add_filter("JPEG image", &["jpg", "jpeg"])
                        .set_file_name(format!("{stem}-edited.png")),
                )
            }
            Action::Resize => {
                if let Some((w, h)) = self.surface.dimensions() {
                    self.dialog = Some(Dialog::Resize { w, h, linked: true });
                }
                return;
            }
            Action::Fit => return self.surface.camera.fit(),
            Action::Actual => return self.surface.camera.actual(),
            Action::Close => {
                self.exiting = true;
                return ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        };
        self.submit(ctx, job);
    }

    fn poll(&mut self, ctx: &Context) {
        if let Some(reply) = self.worker.poll() {
            self.status = reply.status;
            if let Some(event) = reply.product
                && let Some(dialog) = self.studio.receive(ctx, &mut self.shell, event)
            {
                self.dialog = Some(dialog);
            }
            for update in reply.updates {
                self.surface.update(ctx, update);
            }
            if let Some(message) = reply.notice {
                self.shell.notice(message);
            }
            if let Some(path) = reply.confirm {
                self.dialog = Some(Dialog::Replace(path));
            }
            if let Some(error) = reply.error {
                self.dialog = Some(Dialog::Error(error));
            }
        }
    }

    fn shortcuts(&mut self, ctx: &Context) -> Option<Action> {
        if ctx.wants_keyboard_input() {
            return None;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.cancel(ctx);
            return None;
        }
        if self.surface.dragging() {
            return None;
        }
        ctx.input(|i| {
            let ctrl = i.modifiers.command;
            if ctrl && i.key_pressed(Key::O) {
                return Some(Action::Open);
            }
            if ctrl && i.key_pressed(Key::N) {
                return Some(Action::Job(Job::Load(Source::Blank)));
            }
            // egui-winit consumes V-down to paste text even if only a bitmap is present.
            if i.events.iter().any(|e| matches!(
                e, Event::Key { key: Key::V, modifiers, pressed: false, .. } if modifiers.command
            )) {
                return Some(Action::Job(Job::Load(Source::Clipboard)));
            }
            self.surface.dimensions()?;
            if i.events.iter().any(|e| matches!(e, Event::Copy)) {
                return Some(Action::Job(Job::Copy));
            }
            if ctrl {
                if i.key_pressed(Key::S) {
                    return Some(Action::Save);
                }
                if (i.key_pressed(Key::Y) || (i.modifiers.shift && i.key_pressed(Key::Z)))
                    && self.status.redo
                {
                    return Some(Action::Job(Job::Redo));
                }
                if i.key_pressed(Key::Z) && !i.modifiers.shift && self.status.undo {
                    return Some(Action::Job(Job::Undo));
                }
                if i.key_pressed(Key::Num0) {
                    return Some(Action::Fit);
                }
                if i.key_pressed(Key::Num1) {
                    return Some(Action::Actual);
                }
                if i.key_pressed(Key::R) {
                    return Some(Action::Resize);
                }
                if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                    self.surface.camera.zoom_by(1.25, Vec2::ZERO);
                } else if i.key_pressed(Key::Minus) {
                    self.surface.camera.zoom_by(0.8, Vec2::ZERO);
                }
            } else if i.modifiers.is_none() {
                if let Some(area) = self.surface.crop
                    && i.key_pressed(Key::Enter)
                {
                    return Some(Action::Job(Job::Transform(Transform::Crop(area))));
                }
                for (index, key) in [Key::P, Key::A, Key::R, Key::T, Key::C, Key::H]
                    .into_iter()
                    .enumerate()
                {
                    if i.key_pressed(key) {
                        self.tools.index = index;
                    }
                }
            }
            None
        })
    }

    fn toolbar(&mut self, ui: &mut Ui, t: Palette, loaded: bool) -> Option<Action> {
        let mut action = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            if ui
                .button("Open…")
                .on_hover_text("Open an image   Ctrl+O")
                .clicked()
            {
                action = Some(Action::Open);
            }
            if ui
                .button("Paste")
                .on_hover_text("Paste a clipboard image   Ctrl+V")
                .clicked()
            {
                action = Some(Action::Job(Job::Load(Source::Clipboard)));
            }
            if ui
                .button("New")
                .on_hover_text("New white image   Ctrl+N")
                .clicked()
            {
                action = Some(Action::Job(Job::Load(Source::Blank)));
            }
            if !loaded {
                return;
            }
            ui.separator();
            for (icon, label, enabled, job) in [
                ("\u{e7a7}", "Undo   Ctrl+Z", self.status.undo, Job::Undo),
                ("\u{e7a6}", "Redo   Ctrl+Y", self.status.redo, Job::Redo),
            ] {
                let button = Button::new(RichText::new(icon).font(pulse_ui::symbol(16.)));
                if ui
                    .add_enabled(enabled, button)
                    .on_hover_text(label)
                    .clicked()
                {
                    action = Some(Action::Job(job));
                }
            }
            ui.menu_button("Rotate", |ui| {
                for (label, transform) in [
                    ("Left 90°", Transform::Left),
                    ("Right 90°", Transform::Right),
                ] {
                    if ui.button(label).clicked() {
                        action = Some(Action::Job(Job::Transform(transform)));
                        ui.close();
                    }
                }
            });
            if ui
                .button("Resize")
                .on_hover_text("Resize image   Ctrl+R")
                .clicked()
            {
                action = Some(Action::Resize);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pulse_ui::primary(ui, t, "Save as…")
                    .on_hover_text("Save PNG or JPEG   Ctrl+S")
                    .clicked()
                {
                    action = Some(Action::Save);
                }
                if ui
                    .button("Copy")
                    .on_hover_text("Copy flattened image   Ctrl+C")
                    .clicked()
                {
                    action = Some(Action::Job(Job::Copy));
                }
            });
        });
        action
    }

    fn info(&mut self, ui: &mut Ui, t: Palette, (w, h): (u32, u32)) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let marker = if self.status.dirty { " •" } else { "" };
            ui.add_sized(
                [(ui.available_width() - 430.).clamp(90., 330.), 28.],
                Label::new(
                    RichText::new(format!("{}{marker}", self.status.name))
                        .font(pulse_ui::bold(15.)),
                )
                .truncate()
                .halign(Align::Min),
            )
            .on_hover_text(&self.status.name);
            ui.label(pulse_ui::small(t, format!("{w} × {h} px")));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let camera = &mut self.surface.camera;
                if ui
                    .button("Fit")
                    .on_hover_text("Fit image   Ctrl+0")
                    .clicked()
                {
                    camera.fit();
                }
                if ui
                    .button("1:1")
                    .on_hover_text("Actual pixels   Ctrl+1")
                    .clicked()
                {
                    camera.actual();
                }
                if ui.button("+").on_hover_text("Zoom in").clicked() {
                    camera.zoom_by(1.25, Vec2::ZERO);
                }
                ui.add_sized([59., 26.], Label::new(format!("{:.0}%", camera.percent)));
                if ui.button("−").on_hover_text("Zoom out").clicked() {
                    camera.zoom_by(0.8, Vec2::ZERO);
                }
            });
        });
    }

    fn dialog(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let t = self.shell.t;
        let title = match &dialog {
            Dialog::Discard(_) => "Unsaved changes",
            Dialog::Replace(_) => "Replace this file?",
            Dialog::Export(_) => "Export reviewed copies?",
            Dialog::Exported(_) => "Product shot results",
            Dialog::Resize { .. } => "Resize image",
            Dialog::Error(_) => "Canvas couldn’t complete that",
        };
        let mut confirmed = false;
        let done = pulse_ui::dialog(ctx, t, title, |ui| {
            let mut can_apply = true;
            let label = match &mut dialog {
                Dialog::Discard(_) => {
                    ui.label("Discard the current changes and undo history? Cancel to save a copy first.");
                    "Discard"
                }
                Dialog::Replace(path) => {
                    ui.label(format!(
                        "The existing file will be replaced:\n{}",
                        path.display()
                    ));
                    "Replace"
                }
                Dialog::Export(folder) => {
                    can_apply = self.studio.confirm(ui);
                    ui.label(folder.display().to_string());
                    ui.label(pulse_ui::small(t, "Shot-001.png, Shot-002.png, … in list order. Each file must match its approved preview."));
                    "Export PNGs"
                }
                Dialog::Exported(report) => {
                    ui.label(format!(
                        "{} exported  ·  {} failed{}",
                        report.done,
                        report.errors.len(),
                        if report.stopped { "  ·  Stopped" } else { "" }
                    ));
                    ui.label(report.folder.display().to_string());
                    ScrollArea::vertical().max_height(220.).show(ui, |ui| {
                        for (i, error) in &report.errors {
                            ui.colored_label(
                                t.danger,
                                format!("{}  ·  {error}", product::output_name(*i)),
                            );
                        }
                    });
                    return ui.button("Close").clicked();
                }
                Dialog::Resize { w, h, linked } => {
                    let (ow, oh) = self.surface.dimensions().unwrap_or((1, 1));
                    let limit = ctx
                        .input(|i| i.max_texture_side as u32)
                        .min(pixels::MAX_SIDE);
                    ui.horizontal(|ui| {
                        ui.label("Width");
                        let width = ui
                            .add(DragValue::new(w).range(1..=limit).suffix(" px"))
                            .changed();
                        ui.label("Height");
                        let height = ui
                            .add(DragValue::new(h).range(1..=limit).suffix(" px"))
                            .changed();
                        if *linked {
                            if width {
                                *h = ((*w * oh + ow / 2) / ow).max(1);
                            } else if height {
                                *w = ((*h * ow + oh / 2) / oh).max(1);
                            }
                        }
                    });
                    if ui.checkbox(linked, "Keep original proportions").changed() && *linked {
                        *h = ((*w * oh + ow / 2) / ow).max(1);
                    }
                    if let Err(error) = pixels::check_size((*w, *h), limit) {
                        ui.colored_label(t.danger, error.to_string());
                        can_apply = false;
                    }
                    "Resize"
                }
                Dialog::Error(error) => {
                    ui.label(error.as_str());
                    return ui.button("OK").clicked();
                }
            };
            ui.horizontal(|ui| {
                confirmed = ui.add_enabled(can_apply, Button::new(label)).clicked();
                ui.button("Cancel").clicked() || confirmed
            })
            .inner
        });
        if !done {
            self.dialog = Some(dialog);
        } else if confirmed {
            let action = match dialog {
                Dialog::Discard(action) => action,
                Dialog::Replace(path) => Action::Job(Job::Replace(path)),
                Dialog::Export(folder) => Action::Job(self.studio.publish(folder)),
                Dialog::Resize { w, h, .. } => Action::Job(Job::Transform(Transform::Resize(w, h))),
                Dialog::Error(_) | Dialog::Exported(_) => return,
            };
            self.execute(ctx, frame, action, true);
        }
    }
}

impl eframe::App for Canvas {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.poll(ctx);
        let busy = self.worker.progress;
        if ctx.input(|i| i.viewport().close_requested())
            && !self.exiting
            && (busy.is_some() || self.status.dirty || self.surface.dragging())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if busy.is_none() {
                self.cancel(ctx);
                self.dialog = Some(Dialog::Discard(Action::Close));
            } else {
                self.shell
                    .notice("Wait for the image operation to finish before closing.");
            }
        }
        let enabled = busy.is_none() && self.dialog.is_none();
        let progress = busy.and_then(|(label, since)| {
            let delay = Duration::from_millis(150).saturating_sub(since.elapsed());
            if delay.is_zero() {
                Some(label)
            } else {
                ctx.request_repaint_after(delay);
                None
            }
        });
        let prev = self.tools.index;
        let dropped = if enabled {
            pulse_ui::dropped(ctx)
        } else {
            Vec::new()
        };
        let mut action = None;
        if enabled {
            if dropped.len() > 1 || (prev == STUDIO && !dropped.is_empty()) {
                self.tools.index = STUDIO;
                self.studio.add(
                    dropped.into_iter().map(product::Source::File),
                    &mut self.shell,
                );
            } else if let Some(path) = dropped.into_iter().next() {
                action = Some(Action::Job(Job::Load(Source::File(path))));
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::E)) {
                self.tools.index = STUDIO;
            } else if prev != STUDIO {
                action = self.shortcuts(ctx);
            }
        }
        self.shell.nav(
            ctx,
            &mut self.tools.index,
            TOOLS,
            "Ctrl+E  Product shots\nSpace + drag to pan",
        );
        if prev != self.tools.index {
            self.cancel(ctx);
            self.studio.cancel_drag();
            self.tools.changed();
            if self.tools.index == STUDIO
                && enabled
                && self.studio.empty()
                && self.surface.dimensions().is_some()
            {
                action = Some(Action::Job(studio::Task::Snapshot.job()));
            }
        }
        let t = self.shell.t;
        pulse_ui::body(t).show(ctx, |ui| {
            if !enabled {
                ui.disable();
                if self.dialog.is_none() && progress.is_none() {
                    ui.set_opacity(1.);
                }
            }
            let dimensions = self.surface.dimensions();
            if self.tools.index == STUDIO {
                if let Some(job) = self.studio.show(
                    ui,
                    &mut self.shell,
                    frame,
                    dimensions.is_some(),
                    enabled,
                    self.worker.idle(),
                ) {
                    action = Some(Action::Job(job));
                }
                return;
            }
            action = self.toolbar(ui, t, dimensions.is_some()).or(action.take());
            if let Some(size) = dimensions {
                action = self
                    .tools
                    .options(ui, t, &mut self.surface.crop)
                    .or(action.take());
                self.info(ui, t, size);
                action = self
                    .surface
                    .show(ui, t, &mut self.tools, enabled)
                    .or(action.take());
            } else {
                ui.add_space((ui.available_height() * 0.5 - 115.).max(12.));
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("\u{e91b}")
                            .font(pulse_ui::symbol(50.))
                            .color(t.accent),
                    );
                    ui.heading("Annotate a screenshot");
                    ui.label(pulse_ui::small(
                        t,
                        "Drop a PNG, JPEG, BMP or WebP here, or paste a bitmap from the clipboard.",
                    ));
                    ui.add_space(6.);
                    if pulse_ui::primary(ui, t, "Paste screenshot   Ctrl+V").clicked() {
                        action = Some(Action::Job(Job::Load(Source::Clipboard)));
                    }
                });
            }
        });
        if enabled && let Some(action) = action {
            self.execute(ctx, frame, action, false);
        }
        if let Some(label) = progress {
            Area::new("progress".into())
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    pulse_ui::card(t).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(label);
                            self.studio.progress(ui);
                        })
                    });
                });
        }
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let p = ctx.layer_painter(LayerId::new(Order::Foreground, "drop".into()));
            p.rect_filled(ctx.content_rect(), 0, Color32::from_black_alpha(180));
            p.text(
                ctx.content_rect().center(),
                Align2::CENTER_CENTER,
                if self.tools.index == STUDIO || ctx.input(|i| i.raw.hovered_files.len() > 1) {
                    "Add product screenshots"
                } else {
                    "Drop image to open"
                },
                pulse_ui::bold(25.),
                Color32::WHITE,
            );
        }
        self.dialog(ctx, frame);
        self.shell.finish(ctx);
    }
}
