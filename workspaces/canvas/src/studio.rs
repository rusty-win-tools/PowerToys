use crate::{
    Dialog,
    document::{Area, Document},
    pixels,
    product::{
        self, Framing, Layout, MAX_MASKS, MAX_SHOTS, Progress, Proof, Report, Shot, Size, Source,
        Style,
    },
    view::Camera,
    worker::Job,
};
use anyhow::{Context as _, Result};
use pulse_ui::{self as p, Palette, Shell, eframe, egui::*};
use rfd::FileDialog;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const STYLE_FILE: &str = "product-style-v1.json";

pub enum Task {
    Pick(FileDialog),
    Snapshot,
    Render(u64, Shot, Style),
    ChooseFolder(FileDialog),
    Publish(Vec<Shot>, Style, PathBuf, Arc<Progress>),
    Keep(Style, PathBuf),
}

pub enum Event {
    Add(Vec<Source>),
    Preview(u64, Result<(ColorImage, Layout, Proof)>),
    Folder(Option<PathBuf>),
    Published(Result<Report>),
    Kept(Style),
}

impl Task {
    pub fn job(self) -> Job {
        Job::Product(Box::new(self))
    }

    pub fn progress(&self) -> Option<&'static str> {
        Some(match self {
            Self::Pick(_) => "Choose screenshots…",
            Self::Snapshot => "Taking an editor snapshot…",
            Self::Render(..) => return None,
            Self::ChooseFolder(_) => "Choose an output folder…",
            Self::Publish(..) => "Writing new PNG files…",
            Self::Keep(..) => "Saving the style…",
        })
    }

    pub fn run(self, doc: Option<&Document>, limit: u32) -> Result<Event> {
        Ok(match self {
            Self::Pick(dialog) => Event::Add(
                dialog
                    .pick_files()
                    .unwrap_or_default()
                    .into_iter()
                    .map(Source::File)
                    .collect(),
            ),
            Self::Snapshot => {
                let doc = doc.context("Open a screenshot in the editor first")?;
                Event::Add(vec![Source::Editor(
                    doc.name.clone(),
                    Arc::new(doc.image.clone()),
                )])
            }
            Self::Render(revision, shot, style) => Event::Preview(
                revision,
                pixels::check_size(style.size.dimensions(), limit)
                    .and_then(|_| product::render(&shot, &style))
                    .map(|result| (pixels::texture(&result.image), result.layout, result.proof)),
            ),
            Self::ChooseFolder(dialog) => Event::Folder(dialog.pick_folder()),
            Self::Publish(shots, style, folder, progress) => {
                Event::Published(product::publish(&shots, &style, &folder, &progress))
            }
            Self::Keep(style, path) => {
                style.save(&path)?;
                Event::Kept(style)
            }
        })
    }
}

struct Preview {
    texture: TextureHandle,
    layout: Layout,
    proof: Proof,
}

pub struct Studio {
    shots: Vec<Shot>,
    selected: usize,
    style: Style,
    kept: Option<Style>,
    pending: Option<Instant>,
    revision: u64,
    error: Option<String>,
    preview: Option<Preview>,
    camera: Camera,
    drag: Option<Pos2>,
    checks: [bool; 2],
    progress: Option<Arc<Progress>>,
}

impl Studio {
    pub fn new(shell: &mut Shell) -> Self {
        let kept = Style::load(&shell.dir.join(STYLE_FILE)).unwrap_or_else(|e| {
            shell.notice(format!("Could not read the saved product style: {e:#}"));
            None
        });
        Self {
            shots: Vec::new(),
            selected: 0,
            style: kept.clone().unwrap_or_default(),
            kept,
            pending: None,
            revision: 0,
            error: None,
            preview: None,
            camera: Camera::default(),
            drag: None,
            checks: [false; 2],
            progress: None,
        }
    }

    pub fn empty(&self) -> bool {
        self.shots.is_empty()
    }

    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }

    pub fn add(&mut self, inputs: impl IntoIterator<Item = Source>, shell: &mut Shell) {
        let first = self.shots.len();
        let mut skipped = 0;
        for input in inputs {
            let duplicate = self.shots.iter().any(|shot| match (&shot.source, &input) {
                (Source::File(a), Source::File(b)) => a == b,
                (Source::Editor(..), Source::Editor(..)) => true,
                _ => false,
            });
            if duplicate || self.shots.len() == MAX_SHOTS {
                skipped += 1;
            } else {
                self.shots.push(Shot::new(input));
            }
        }
        if skipped > 0 {
            shell.notice(format!(
                "Skipped {skipped} duplicates or extra images. Limit: {MAX_SHOTS}."
            ));
        }
        if self.shots.len() > first {
            self.select(first);
        }
    }

    fn schedule(&mut self, delay: Duration) {
        self.revision = self.revision.wrapping_add(1);
        self.preview = None;
        self.error = None;
        self.drag = None;
        self.pending = (!self.empty()).then(|| Instant::now() + delay);
    }

    fn select(&mut self, index: usize) {
        self.selected = index.min(self.shots.len().saturating_sub(1));
        self.checks = [self
            .shots
            .get(self.selected)
            .is_some_and(|s| s.approval.is_some()); 2];
        self.camera.fit();
        self.schedule(Duration::ZERO);
    }

    fn restyle(&mut self) {
        for shot in &mut self.shots {
            shot.approval = None;
        }
        self.checks = [false; 2];
        self.camera.fit();
        self.schedule(Duration::from_millis(180));
    }

    fn mask(&mut self, area: Option<Area>) {
        let shot = &mut self.shots[self.selected];
        if let Some(area) = area {
            if shot.masks.len() >= MAX_MASKS {
                return;
            }
            shot.masks.push(area);
        } else if shot.masks.pop().is_none() {
            return;
        }
        shot.approval = None;
        self.checks = [false; 2];
        self.schedule(Duration::ZERO);
    }

    pub fn receive(&mut self, ctx: &Context, shell: &mut Shell, event: Event) -> Option<Dialog> {
        match event {
            Event::Add(inputs) => self.add(inputs, shell),
            // A user may keep editing or move to another shot while we render.
            Event::Preview(revision, _) if revision != self.revision => return None,
            Event::Preview(_, Ok((image, layout, proof))) => {
                let shot = &mut self.shots[self.selected];
                shot.original = Some(proof.original);
                if shot.approval.is_some_and(|approved| approved != proof) {
                    shot.approval = None;
                    self.checks = [false; 2];
                }
                self.preview = Some(Preview {
                    texture: ctx.load_texture("product proof", image, TextureOptions::LINEAR),
                    layout,
                    proof,
                });
            }
            Event::Preview(_, Err(error)) => {
                self.shots[self.selected].approval = None;
                self.checks = [false; 2];
                self.error = Some(format!("{error:#}"));
            }
            Event::Folder(path) => return path.map(Dialog::Export),
            Event::Published(result) => {
                self.progress = None;
                let report = match result {
                    Ok(report) => report,
                    Err(error) => return Some(Dialog::Error(format!("{error:#}"))),
                };
                for &(i, _) in &report.errors {
                    self.shots[i].approval = None;
                    if i == self.selected {
                        self.select(i);
                    }
                }
                return Some(Dialog::Exported(report));
            }
            Event::Kept(style) => {
                self.kept = Some(style);
                shell.notice("Style saved for next time. No images or redactions saved.");
            }
        }
        None
    }

    fn ready(&self) -> bool {
        self.preview.is_some()
            && self.drag.is_none()
            && self.shots.iter().all(|s| s.approval.is_some())
    }

    pub fn confirm(&self, ui: &mut Ui) -> bool {
        ui.label(format!(
            "{} new PNG files  ·  {}",
            self.shots.len(),
            self.style.size.label()
        ));
        ui.label("Use the reviewed, flattened previews. Originals and existing files will not be replaced.");
        ui.label("Output folder:");
        self.ready()
    }

    pub fn publish(&mut self, folder: PathBuf) -> Job {
        let progress = Arc::new(Progress::default());
        self.progress = Some(progress.clone());
        Task::Publish(self.shots.clone(), self.style.clone(), folder, progress).job()
    }

    pub fn progress(&self, ui: &mut Ui) {
        if let Some(progress) = &self.progress {
            ui.label(format!("{} / {}", progress.current(), self.shots.len()));
            if ui
                .button("Stop")
                .on_hover_text("Stop after the current screenshot")
                .clicked()
            {
                progress.stop();
            }
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        shell: &mut Shell,
        frame: &eframe::Frame,
        loaded: bool,
        enabled: bool,
        idle: bool,
    ) -> Option<Job> {
        let t = shell.t;
        let keys = enabled && !ui.ctx().wants_keyboard_input();
        let key = |mods, key| keys && ui.ctx().input_mut(|i| i.consume_key(mods, key));
        let mut add = key(Modifiers::CTRL, Key::O);
        let mut export = key(Modifiers::CTRL, Key::S);
        if key(Modifiers::NONE, Key::Escape) {
            self.cancel_drag();
        }
        if !self.empty() {
            if key(Modifiers::CTRL, Key::Z) {
                self.mask(None);
            }
            if key(Modifiers::ALT, Key::ArrowLeft) {
                self.select(self.selected.saturating_sub(1));
            } else if key(Modifiers::ALT, Key::ArrowRight) {
                self.select(self.selected + 1);
            }
        }
        let mut task = None;
        let reviewed = self.shots.iter().filter(|s| s.approval.is_some()).count();
        p::header(ui, "Product shots", |ui| {
            let button = format!("Export {reviewed}/{}…", self.shots.len());
            export |= ui
                .add_enabled_ui(self.ready(), |ui| p::primary(ui, t, &button))
                .inner
                .on_hover_text("Check both privacy reminders on every preview  ·  Ctrl+S")
                .clicked();
            let snapshot = self
                .shots
                .iter()
                .any(|s| matches!(s.source, Source::Editor(..)));
            if ui
                .add_enabled(
                    loaded && !snapshot && self.shots.len() < MAX_SHOTS,
                    Button::new("Use editor"),
                )
                .on_hover_text(
                    "Add the current edited pixels. Remove an older editor snapshot first.",
                )
                .clicked()
            {
                task = Some(Task::Snapshot);
            }
            add |= ui
                .add_enabled(self.shots.len() < MAX_SHOTS, Button::new("Add files…"))
                .on_hover_text("Choose multiple screenshots  ·  Ctrl+O")
                .clicked();
        });
        if add {
            task = Some(Task::Pick(
                FileDialog::new()
                    .set_parent(frame)
                    .set_title("Add product screenshots")
                    .add_filter("Pictures", &["png", "jpg", "jpeg", "bmp", "webp"]),
            ));
        } else if export {
            if self.ready() {
                task = Some(Task::ChooseFolder(
                    FileDialog::new()
                        .set_parent(frame)
                        .set_title("Choose a folder for new PNG copies"),
                ));
            } else {
                shell.notice("Preview and check both privacy reminders on each screenshot first.");
            }
        }
        if !self.empty() {
            self.navigation(ui);
        }
        let width = (ui.available_width() * 0.31).clamp(224., 276.);
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                vec2(width, height), p::egui::Layout::top_down(Align::Min), |ui| {
                    ScrollArea::vertical().id_salt("product controls").auto_shrink([false, false])
                        .show(ui, |ui| {
                            if self.controls(ui, t) {
                                task = Some(Task::Keep(self.style.clone(), shell.dir.join(STYLE_FILE)));
                            }
                        });
                },
            );
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), height), p::egui::Layout::top_down(Align::Min), |ui| {
                    if self.empty() {
                        p::empty(ui, t, "\u{e8b5}", "Build a matching set",
                            "Choose or drop screenshots. For pasted or annotated images, use the editor first. Each shot gets a private review before any PNG is written.");
                    } else {
                        self.review(ui, t, enabled);
                    }
                },
            );
        });
        if enabled
            && idle
            && task.is_none()
            && let Some(deadline) = self.pending
        {
            let wait = deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                self.pending = None;
                task = Some(Task::Render(
                    self.revision,
                    self.shots[self.selected].clone(),
                    self.style.clone(),
                ));
            } else {
                ui.ctx().request_repaint_after(wait);
            }
        }
        task.map(Task::job)
    }

    fn navigation(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let mut next = self.selected;
            if p::glyph_button(ui, "\u{e76b}", "Previous shot  ·  Alt+Left").clicked() {
                next = next.saturating_sub(1);
            }
            let label = |i: usize| {
                let shot = &self.shots[i];
                let flag = if shot.approval.is_some() {
                    "Checked"
                } else {
                    "Review"
                };
                format!("{:03}  ·  {flag}  ·  {}", i + 1, shot.source.name())
            };
            ComboBox::from_id_salt("screenshots")
                .width((ui.available_width() - 300.).max(160.))
                .truncate()
                .selected_text(label(next))
                .show_ui(ui, |ui| {
                    for i in 0..self.shots.len() {
                        ui.selectable_value(&mut next, i, label(i));
                    }
                });
            if p::glyph_button(ui, "\u{e76c}", "Next shot  ·  Alt+Right").clicked() {
                next = (next + 1).min(self.shots.len() - 1);
            }
            if ui
                .button("Remove")
                .on_hover_text("Remove this shot and its redactions from the list, not from disk")
                .clicked()
            {
                self.shots.remove(self.selected);
                self.select(self.selected);
            } else if next != self.selected {
                self.select(next);
            }
            ui.menu_button("Clear", |ui| {
                if ui.button("Discard all previews and redactions").clicked() {
                    self.shots.clear();
                    self.select(0);
                    ui.close();
                }
            });
            ui.with_layout(p::egui::Layout::right_to_left(Align::Center), |ui| {
                if ui.button("1:1").clicked() {
                    self.camera.actual();
                }
                if ui.button("Fit").clicked() {
                    self.camera.fit();
                }
            });
        });
    }

    fn controls(&mut self, ui: &mut Ui, t: Palette) -> bool {
        let previous = self.style.clone();
        let mut keep = false;
        p::card(t).inner_margin(Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.;
            ui.spacing_mut().interact_size.y = 28.;
            ui.label(p::section("Set style"));
            ComboBox::from_id_salt("output size")
                .width(ui.available_width())
                .selected_text(self.style.size.label())
                .show_ui(ui, |ui| {
                    for size in [
                        Size::Wide,
                        Size::FullHd,
                        Size::Link,
                        Size::Square,
                        Size::Portrait,
                    ] {
                        ui.selectable_value(&mut self.style.size, size, size.label());
                    }
                });
            ui.horizontal_wrapped(|ui| {
                ui.label("Padding");
                ui.add(
                    DragValue::new(&mut self.style.padding)
                        .range(0..=180)
                        .suffix(" px"),
                );
            });
            ui.checkbox(&mut self.style.trim, "Auto-trim border")
                .on_hover_text(
                    "Trim a transparent or nearly uniform edge when all four corners agree.",
                );
            if self.style.trim {
                ui.horizontal(|ui| {
                    ui.label("Tolerance");
                    ui.add(DragValue::new(&mut self.style.tolerance).range(0..=32));
                });
            }
            ui.separator();
            ui.label(p::section("Background"));
            ui.horizontal_wrapped(|ui| {
                ui.color_edit_button_srgb(&mut self.style.background)
                    .on_hover_text("Base color");
                if self.style.gradient {
                    ui.color_edit_button_srgb(&mut self.style.end)
                        .on_hover_text("Gradient end");
                }
                ui.checkbox(&mut self.style.gradient, "Gradient");
            });
            ui.checkbox(&mut self.style.shadow, "Drop shadow");
            ui.separator();
            ui.label(p::section("Frame"));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 3.;
                ui.selectable_value(&mut self.style.frame, Framing::Bare, "Bare");
                ui.selectable_value(&mut self.style.frame, Framing::Outline, "Line");
                ui.selectable_value(&mut self.style.frame, Framing::Title, "Title");
            });
            if self.style.frame != Framing::Bare {
                ui.horizontal(|ui| {
                    ui.color_edit_button_srgb(&mut self.style.accent);
                    ui.label("Accent color");
                });
            }
            if self.style.frame == Framing::Title {
                ui.add(
                    TextEdit::singleline(&mut self.style.brand)
                        .hint_text("Your brand or product")
                        .char_limit(32)
                        .desired_width(ui.available_width()),
                );
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                keep = ui
                    .button("Keep style")
                    .on_hover_text(
                        "Replace the saved style for next time, including the brand label",
                    )
                    .clicked();
                if ui
                    .add_enabled(self.kept.is_some(), Button::new("Recall"))
                    .clicked()
                    && let Some(saved) = &self.kept
                {
                    self.style = saved.clone();
                }
                if ui.button("Reset").clicked() {
                    self.style = Style::default();
                }
            });
            ui.label(p::small(
                t,
                "One style for all shots. Style changes reset the privacy checks.",
            ));
        });
        if previous != self.style {
            self.restyle();
        }
        keep
    }

    fn review(&mut self, ui: &mut Ui, t: Palette, enabled: bool) {
        ui.spacing_mut().item_spacing.y = 5.;
        ui.spacing_mut().interact_size.y = 28.;
        let count = self.shots[self.selected].masks.len();
        ui.horizontal_wrapped(|ui| {
            let layout = self.preview.as_ref().map(|p| p.layout);
            for (label, bottom) in [("Cover top", false), ("Cover bottom", true)] {
                if ui
                    .add_enabled(layout.is_some() && count < MAX_MASKS, Button::new(label))
                    .on_hover_text("Cover 10% of the visible screenshot")
                    .clicked()
                    && let Some(layout) = layout
                {
                    self.mask(Some(layout.band(bottom)));
                }
            }
            if ui
                .add_enabled(count > 0, Button::new("Undo cover"))
                .on_hover_text("Ctrl+Z")
                .clicked()
            {
                self.mask(None);
            }
            ui.label(p::small(t, format!("{count} / {MAX_MASKS}")));
        });
        if let Some(error) = &self.error {
            ui.colored_label(t.danger, error);
            if ui.button("Reload and clear covers").clicked() {
                let shot = &mut self.shots[self.selected];
                shot.original = None;
                shot.masks.clear();
                self.select(self.selected);
            }
            return;
        }
        let controls = if count >= MAX_MASKS { 158. } else { 130. };
        let height = (ui.available_height() - controls).max(96.);
        let (view, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        ui.painter().rect_filled(view, 8, t.panel);
        if let Some(preview) = &self.preview {
            let crop = preview.layout.crop;
            let (w, h) = preview.layout.source;
            let mask = self.canvas(ui, view, response, enabled);
            let message = format!(
                "{}  ·  {w} × {h} → crop {} × {}  ·  {:.0}%",
                product::output_name(self.selected),
                crop.w,
                crop.h,
                self.camera.percent
            );
            ui.add(Label::new(p::small(t, &message)).truncate())
                .on_hover_text(message);
            if let Some(mask) = mask {
                self.mask(Some(mask));
            }
        } else {
            ui.painter().text(
                view.center(),
                Align2::CENTER_CENTER,
                "Preparing preview…",
                p::bold(p::BODY),
                t.sub,
            );
        }
        ui.add(
            Label::new(p::small(
                t,
                "Drag to redact  ·  Scroll to zoom  ·  Space + drag to pan",
            ))
            .wrap(),
        );
        if count >= MAX_MASKS {
            ui.colored_label(t.warning, "Cover limit reached. Undo one to draw another.");
        }
        ui.add_enabled_ui(self.preview.is_some() && self.drag.is_none(), |ui| {
            let names = ui.checkbox(
                &mut self.checks[0],
                "Checked names, email, avatars and alerts",
            );
            let secrets = ui.checkbox(
                &mut self.checks[1],
                "Checked URLs, paths, tabs and access keys",
            );
            if names.changed() || secrets.changed() {
                self.shots[self.selected].approval = self
                    .preview
                    .as_ref()
                    .filter(|_| self.checks == [true; 2])
                    .map(|preview| preview.proof);
            }
        });
    }

    fn canvas(&mut self, ui: &Ui, view: Rect, response: Response, enabled: bool) -> Option<Area> {
        let preview = self.preview.as_ref()?;
        let pixels = preview.texture.size_vec2();
        let space = ui.input(|i| i.key_down(Key::Space));
        if enabled && response.hovered() && self.drag.is_none() {
            ui.ctx().set_cursor_icon(if space {
                CursorIcon::Grab
            } else {
                CursorIcon::Crosshair
            });
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll != 0.
                && let Some(pointer) = response.hover_pos()
            {
                self.camera
                    .zoom_by((scroll * 0.003).exp(), pointer - view.center());
            }
        }
        if enabled
            && self.drag.is_none()
            && (response.dragged_by(PointerButton::Middle)
                || space && response.dragged_by(PointerButton::Primary))
        {
            self.camera.pan_by(response.drag_delta());
        }
        let image = self
            .camera
            .image_rect(view, pixels, ui.ctx().pixels_per_point());
        let painter = ui.painter_at(view.shrink(2.));
        painter.image(
            preview.texture.id(),
            image,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        if !enabled {
            return None;
        }
        let picture = preview.layout.picture;
        let scale = image.size() / pixels;
        let content = Rect::from_min_size(
            image.min + picture.origin().to_vec2() * scale,
            vec2(picture.w as f32, picture.h as f32) * scale,
        );
        if !space
            && response.drag_started_by(PointerButton::Primary)
            && self.shots[self.selected].masks.len() < MAX_MASKS
        {
            self.drag = ui.input(|i| i.pointer.press_origin());
        }
        if let Some(start) = self.drag
            && let Some(end) = ui.input(|i| i.pointer.interact_pos())
        {
            let drag = Rect::from_two_pos(start, end).intersect(content);
            if drag.is_positive() {
                painter.rect_filled(drag, 0, Color32::from_rgb(15, 19, 29));
                painter.rect_stroke(
                    drag,
                    0,
                    Stroke::new(1_f32, Color32::WHITE),
                    StrokeKind::Inside,
                );
            }
            if response.drag_stopped_by(PointerButton::Primary) {
                self.drag = None;
                let output = |pos: Pos2| ((pos - image.min) / scale).to_pos2();
                return preview
                    .layout
                    .mask(Rect::from_min_max(output(drag.min), output(drag.max)));
            }
        }
        if !ui.input(|i| i.focused && i.pointer.primary_down()) {
            self.drag = None;
        }
        None
    }
}
