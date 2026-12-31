mod looks;
mod overlay;
mod studio;
mod trail;

use looks::{Brush, GALLERY, Library, Look, MAX_LOOKS};
use overlay::{DURATIONS, SHORTCUT, Session};
use pulse_ui::{Palette, Shell, eframe, egui::*};
use std::time::Duration;

pub fn open() {
    pulse_ui::run("MouseFunny", |_, shell| MouseFunny {
        page: 0,
        studio: studio::Studio::default(),
        brush: Brush::default(),
        library: Library::read(&shell.dir),
        dialog: None,
        seconds: 30,
        session: None,
        problem: None,
        shell,
    });
}

struct MouseFunny {
    page: usize,
    shell: Shell,
    studio: studio::Studio,
    brush: Brush,
    library: Result<Library, String>,
    dialog: Option<Dialog>,
    seconds: u64,
    session: Option<Session>,
    problem: Option<String>,
}

enum Edit {
    Save { name: String, focus: bool },
    Delete(usize),
}

struct Dialog {
    edit: Edit,
    error: Option<String>,
}

impl MouseFunny {
    fn monitor(&mut self, ctx: &Context) {
        if let Some(outcome) = self.session.as_mut().and_then(Session::finished) {
            self.session = None;
            match outcome {
                Ok(status) => self.shell.notice(status),
                Err(problem) => {
                    self.shell.notice(&problem);
                    self.problem = Some(problem);
                }
            }
        }
        if let Some(run) = &self.session {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                run.stop();
            }
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    fn status_bar(&self, ui: &mut Ui) {
        let Some(run) = &self.session else { return };
        let t = self.shell.t;
        let (seconds, fraction) = run.remaining();
        ui.horizontal(|ui| {
            if pulse_ui::primary(ui, t, "Stop overlay")
                .on_hover_text("Esc in this app")
                .clicked()
            {
                run.stop();
            }
            pulse_ui::badge(ui, t, &format!("{}   ·   {seconds} s", run.status()));
            ui.label(run.brush.look.effect.name());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(pulse_ui::small(t, format!("Stop anywhere: {SHORTCUT}")));
            });
        });
        pulse_ui::meter(ui, t, fraction, t.accent);
    }

    fn playground(&mut self, ui: &mut Ui, height: f32) {
        let t = self.shell.t;
        pulse_ui::header(ui, "Motion studio", |ui| {
            if pulse_ui::primary(ui, t, "Save look")
                .on_hover_text("Ctrl+S")
                .clicked()
            {
                self.begin_save();
            }
            let label = if self.studio.demo {
                "Stop demo"
            } else {
                "Play demo"
            };
            if ui
                .add_enabled(!self.brush.reduced, Button::new(label))
                .on_hover_text("Ctrl+D")
                .on_disabled_hover_text("Demo off in reduced motion")
                .clicked()
            {
                self.studio.toggle_demo();
            }
            if ui
                .button("Reset")
                .on_hover_text("Restore the original look; keep your motion preference")
                .clicked()
            {
                self.brush.look = Brush::default().look;
                self.studio = studio::Studio::default();
            }
        });
        let before = self.brush.reduced;
        self.studio.show(ui, t, &mut self.brush, height - 58.);
        if !before
            && self.brush.reduced
            && let Some(session) = &self.session
        {
            session.stop();
        }
    }

    fn begin_save(&mut self) {
        match &self.library {
            Err(_) => {
                self.page = 1;
                self.shell
                    .notice("Recover your saved looks before adding another.");
            }
            Ok(library) if library.0.len() >= MAX_LOOKS => {
                self.page = 1;
                self.shell
                    .notice("Your collection is full. Remove a saved look first.");
            }
            Ok(_) => {
                self.dialog = Some(Dialog {
                    edit: Edit::Save {
                        name: String::new(),
                        focus: true,
                    },
                    error: None,
                })
            }
        }
    }

    fn gallery(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        pulse_ui::header(ui, "Look book", |ui| {
            if pulse_ui::primary(ui, t, "Save current look").clicked() {
                self.begin_save();
            }
        });
        let count = if ui.available_width() >= 735. { 3 } else { 2 };
        let mut load = None;
        let mut delete = None;
        if let Ok(library) = &self.library {
            ui.horizontal(|ui| {
                ui.label(pulse_ui::section("My looks"));
                pulse_ui::badge(ui, t, &format!("{} / {MAX_LOOKS}", library.0.len()));
            });
            if library.0.is_empty() {
                ui.label(pulse_ui::small(
                    t,
                    "Choose a collection look or mix your own in the studio. Ctrl+S saves it here.",
                ));
            }
            for (row, chunk) in library.0.chunks(count).enumerate() {
                let frame =
                    |i: usize| look_frame(t, chunk.get(i).map(|item| item.look), self.brush);
                pulse_ui::framed_row(ui, count, frame, |cols| {
                    for (i, item) in chunk.iter().enumerate() {
                        let (selected, remove) =
                            card(cols[i], t, &item.name, item.look, self.brush, true);
                        if selected {
                            load = Some(item.look);
                        }
                        if remove {
                            delete = Some(row * count + i);
                        }
                    }
                });
            }
        } else if let Err(error) = &self.library {
            ui.colored_label(t.warning, format!("Can't load looks.json: {error}"));
            ui.label("Saved looks are protected from overwriting. Check the file in your app data folder, then retry.");
            if ui.button("Retry reading looks").clicked() {
                self.library = Library::read(&self.shell.dir);
            }
        }
        ui.label(pulse_ui::section("Studio collection"));
        for chunk in GALLERY.chunks(count) {
            let frame = |i: usize| look_frame(t, chunk.get(i).map(|&(_, look)| look), self.brush);
            pulse_ui::framed_row(ui, count, frame, |cols| {
                for (col, &(name, look)) in cols.iter_mut().zip(chunk) {
                    if card(col, t, name, look, self.brush, false).0 {
                        load = Some(look);
                    }
                }
            });
        }
        if let Some(look) = load {
            self.brush.look = look;
            self.page = 0;
        }
        if let Some(index) = delete {
            self.dialog = Some(Dialog {
                edit: Edit::Delete(index),
                error: None,
            });
        }
    }

    fn accept(&mut self, edit: &Edit) -> Result<(), String> {
        let mut next = self.library.clone()?;
        let notice = match edit {
            Edit::Save { name, .. } => {
                next.add(name, self.brush.look)?;
                "Saved in Look book."
            }
            Edit::Delete(index) => {
                next.0.remove(*index);
                "Saved look removed."
            }
        };
        next.write(&self.shell.dir)?;
        self.library = Ok(next);
        self.shell.notice(notice);
        Ok(())
    }

    fn dialog(&mut self, ctx: &Context) {
        let Some(mut prompt) = self.dialog.take() else {
            return;
        };
        let t = self.shell.t;
        let (title, confirm) = match prompt.edit {
            Edit::Save { .. } => ("Save this look", "Save look"),
            Edit::Delete(_) => ("Remove saved look?", "Remove"),
        };
        let close = pulse_ui::dialog(ctx, t, title, |ui| {
            let mut enter = false;
            match &mut prompt.edit {
                Edit::Save { name, focus } => {
                    ui.label(pulse_ui::small(t, "Only style controls and canvas colors are saved locally. Motion preference and desktop sessions are separate."));
                    let r = ui.add(
                        TextEdit::singleline(name)
                            .hint_text("Name your look")
                            .desired_width(f32::INFINITY),
                    );
                    if *focus {
                        r.request_focus();
                        *focus = false;
                    }
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                }
                Edit::Delete(index) => {
                    if let Ok(library) = &self.library {
                        ui.label(format!(
                            "“{}” will leave your collection. This can't be undone.",
                            library.0[*index].name
                        ));
                    }
                }
            }
            if let Some(error) = &prompt.error {
                ui.colored_label(t.danger, error);
            }
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    return true;
                }
                if pulse_ui::primary(ui, t, confirm).clicked() || enter {
                    match self.accept(&prompt.edit) {
                        Ok(()) => return true,
                        Err(error) => prompt.error = Some(error),
                    }
                }
                false
            })
            .inner
        });
        if !close {
            self.dialog = Some(prompt);
        }
    }

    fn desktop(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let running = self.session.is_some();
        let brush = self.session.as_ref().map_or(self.brush, |run| run.brush);
        pulse_ui::header(ui, "Desktop overlay", |ui| {
            if ui.button("Edit in studio").clicked() {
                self.page = 0;
            }
            if !running {
                pulse_ui::badge(ui, t, "Off");
            }
        });
        if let Some(issue) = &self.problem {
            ui.colored_label(t.warning, issue);
        }
        pulse_ui::card_row(ui, t, 2, |cols| {
            cols[0].scope(|ui| {
                ui.label(pulse_ui::section(brush.look.effect.name()));
                studio::preview(ui, 150., brush);
                let motion = if brush.reduced { "Reduced motion" } else { "Full motion" };
                ui.label(format!("{}   ·   {motion}", studio::hex(brush.look.color)));
                ui.label(pulse_ui::small(t, format!(
                    "{}% intensity    ·    {}% size    ·    {:.0} ms",
                    brush.look.intensity, brush.look.size, brush.lifetime() * 1000.
                )));
                ui.label(pulse_ui::small(t, "Preview background only. On the desktop, the trail is transparent and clicks pass through."));
            });
            cols[1].scope(|ui| {
                ui.label(pulse_ui::section(if running { "Active session" } else { "One timed session" }));
                ui.label("Shows a temporary effect around your pointer across desktop apps and displays.");
                ui.label(RichText::new(format!("Stop anywhere   {SHORTCUT}")).font(pulse_ui::bold(15.)).color(t.accent));
                ui.label("Or use Esc with this app focused. The timer keeps running if you minimize. Closing stops it.");
                if running {
                    ui.label(pulse_ui::small(t, "This run keeps its starting look. Studio changes apply next time."));
                    if ui.button("Stop now").clicked()
                        && let Some(run) = &self.session
                    {
                        run.stop();
                    }
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().button_padding.x = 7.;
                        for duration in DURATIONS {
                            ui.selectable_value(&mut self.seconds, duration, format!("{duration} s"));
                        }
                    });
                    if pulse_ui::primary(ui, t, &format!("Start overlay for {} s", self.seconds)).clicked() {
                        self.problem = None;
                        match Session::start(self.brush, self.seconds) {
                            Ok(run) => self.session = Some(run),
                            Err(e) => self.problem = Some(e),
                        }
                        ui.ctx().request_repaint();
                    }
                }
            });
        });
        ui.label(pulse_ui::small(t, "Pointer positions are used only to draw the fading trail. No clicks, screen images or cursor changes."));
    }
}

fn look_frame(t: Palette, look: Option<Look>, current: Brush) -> Frame {
    let color = if look == Some(current.look) {
        t.accent
    } else {
        t.line
    };
    pulse_ui::card(t)
        .inner_margin(11)
        .stroke(Stroke::new(1_f32, color))
}

fn card(
    ui: &mut Ui,
    t: Palette,
    title: &str,
    look: Look,
    current: Brush,
    saved: bool,
) -> (bool, bool) {
    let selected = look == current.look;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 5.;
        studio::preview(ui, 85., Brush { look, ..current });
        ui.add(Label::new(RichText::new(title).font(pulse_ui::bold(16.))).truncate())
            .on_hover_text(title);
        ui.label(pulse_ui::small(t, look.effect.name()));
        ui.horizontal(|ui| {
            let load = ui
                .button(if selected { "In studio" } else { "Try look" })
                .clicked();
            let remove = saved && ui.button("Remove").clicked();
            (load, remove)
        })
        .inner
    })
    .inner
}

impl eframe::App for MouseFunny {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.monitor(ctx);
        let old = self.page;
        if self.dialog.is_none() {
            for (i, key) in [Key::Num1, Key::Num2, Key::Num3].into_iter().enumerate() {
                if ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, key)) {
                    self.page = i;
                }
            }
            if ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, Key::S)) {
                self.begin_save();
            }
            if self.page == 0
                && !self.brush.reduced
                && (ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, Key::D))
                    || (self.studio.demo
                        && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))))
            {
                self.studio.toggle_demo();
            }
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e790}", "Motion studio"),
                ("\u{e8a9}", "Look book"),
                ("\u{e7f4}", "Desktop"),
            ],
            "Ctrl+1–3   Switch view",
        );
        pulse_ui::body(self.shell.t).show(ctx, |ui| {
            self.status_bar(ui);
            let height = ui.available_height();
            ScrollArea::vertical()
                .id_salt(("page", self.page))
                .auto_shrink([false, false])
                .show(ui, |ui| match self.page {
                    0 => self.playground(ui, height),
                    1 => self.gallery(ui),
                    _ => self.desktop(ui),
                });
        });
        if old != self.page {
            self.studio = studio::Studio::default();
            ctx.request_repaint();
        }
        self.dialog(ctx);
        self.shell.finish(ctx);
    }
}
