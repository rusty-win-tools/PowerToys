use crate::{
    clock::{self, Clock},
    history::{self, Report, Run},
    plan::{self, Format, Group, Row, Rule, Step},
};
use anyhow::Result;
use pulse_ui::{self as p, Palette, Shell, eframe, egui::*};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

enum Reply {
    Preview(Vec<PathBuf>, Vec<Row>),
    History(Vec<Run>),
    Done(Report),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Apply,
    Undo,
    Forget,
}

impl Command {
    fn label(self) -> &'static str {
        match self {
            Self::Apply => "Apply changes",
            Self::Undo => "Undo batch",
            Self::Forget => "Forget record",
        }
    }
}

struct Job {
    title: &'static str,
    command: Option<Command>,
    result: mpsc::Receiver<Result<Reply>>,
    cancel: Arc<AtomicBool>,
    status: Arc<p::Latest<(f32, String)>>,
    last: (f32, String),
}

impl Job {
    fn spawn(
        ctx: &Context,
        title: &'static str,
        command: Option<Command>,
        f: impl FnOnce(&mut dyn FnMut(usize, usize, &Path) -> bool) -> Result<Reply> + Send + 'static,
    ) -> Self {
        let (send, result) = mpsc::channel();
        let status = p::Latest::new(ctx);
        let post = status.clone();
        let ctx = ctx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        std::thread::spawn(move || {
            let answer = f(&mut |n, total, path| {
                post.post((
                    n as f32 / total.max(1) as f32,
                    format!(
                        "{} / {total}    {}",
                        n + 1,
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ),
                ));
                !stop.load(Ordering::Relaxed)
            });
            let _ = send.send(answer);
            ctx.request_repaint();
        });
        Self {
            title,
            command,
            result,
            cancel,
            status,
            last: (0., String::new()),
        }
    }
}

pub struct Batch {
    shell: Shell,
    page: usize,
    files: Vec<PathBuf>,
    rows: Vec<Row>,
    steps: Vec<Step>,
    selected: usize,
    runs: Vec<Run>,
    run: usize,
    pending: Vec<PathBuf>,
    refresh: Option<Instant>,
    reload: bool,
    job: Option<Job>,
    confirm: Option<Command>,
    errors: Vec<String>,
}

impl Batch {
    pub fn new(ctx: &Context, shell: Shell, pending: Vec<PathBuf>) -> Self {
        let mut app = Self {
            shell,
            page: 0,
            files: vec![],
            rows: vec![],
            steps: vec![affix().into()],
            selected: 0,
            runs: vec![],
            run: 0,
            pending,
            refresh: None,
            reload: true,
            job: None,
            confirm: None,
            errors: vec![],
        };
        app.pump(ctx);
        app
    }

    fn dirty(&mut self) {
        self.refresh = Some(Instant::now() + Duration::from_millis(120));
    }

    fn ready(&self) -> bool {
        self.pending.is_empty() && self.refresh.is_none() && self.job.is_none()
    }

    fn can_apply(&self) -> bool {
        self.ready()
            && self.rows.iter().any(Row::changed)
            && self.rows.iter().all(|r| r.issue.is_none())
    }

    fn pump(&mut self, ctx: &Context) {
        if let Some(job) = &mut self.job {
            if let Some(progress) = job.status.take() {
                job.last = progress;
            }
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(150));
                    return;
                }
                Err(_) => Err(anyhow::anyhow!(
                    "Worker stopped unexpectedly. Check Undo history."
                )),
            };
            let command = job.command;
            self.job = None;
            if command.is_some() {
                self.reload = true;
                self.dirty();
            }
            match result {
                Ok(Reply::Preview(files, rows)) => {
                    self.files = files;
                    self.rows = rows;
                    self.selected = self.selected.min(self.rows.len().saturating_sub(1));
                }
                Ok(Reply::History(runs)) => {
                    self.runs = runs;
                    self.run = self.run.min(self.runs.len().saturating_sub(1));
                }
                Ok(Reply::Done(report)) => {
                    self.shell.notice(format!(
                        "{}   ·   {} completed{}",
                        command.unwrap().label(),
                        report.done,
                        if report.stopped {
                            "   ·   Stopped"
                        } else {
                            ""
                        }
                    ));
                    self.errors = report.errors;
                    if command == Some(Command::Apply) && report.done > 0 {
                        self.files.clear();
                        self.rows.clear();
                        self.run = 0;
                        self.page = 1;
                    }
                }
                Err(e) => self.errors.push(format!("{e:#}")),
            }
        }
        if self.reload {
            self.reload = false;
            let root = self.shell.dir.join("history");
            self.job = Some(Job::spawn(ctx, "Reading undo history", None, move |_| {
                Ok(Reply::History(history::list(&root)?))
            }));
        } else if !self.pending.is_empty() || self.refresh.is_some_and(|at| Instant::now() >= at) {
            let inputs = std::mem::take(&mut self.pending);
            let files = self.files.clone();
            let steps = self.steps.clone();
            self.refresh = None;
            if inputs.is_empty() && files.is_empty() {
                self.rows.clear();
                return;
            }
            self.job = Some(Job::spawn(
                ctx,
                "Checking paths and rules",
                None,
                move |_| {
                    let files = plan::add_paths(files, inputs)?;
                    let rows = plan::preview(&files, &steps);
                    Ok(Reply::Preview(files, rows))
                },
            ));
        } else if let Some(at) = self.refresh {
            ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
        }
    }

    fn execute(&mut self, ctx: &Context, command: Command) {
        let root = self.shell.dir.join("history");
        let steps = self.steps.clone();
        let rows = self.rows.clone();
        let run = self.runs.get(self.run).cloned();
        self.job = Some(Job::spawn(
            ctx,
            command.label(),
            Some(command),
            move |progress| {
                Ok(Reply::Done(match command {
                    Command::Apply => history::apply(&root, &rows, &steps, progress)?,
                    Command::Undo | Command::Forget => {
                        history::undo(&run.unwrap(), command == Command::Forget, progress)?
                    }
                }))
            },
        ));
    }

    fn add_files(&mut self) {
        if let Some(files) = rfd::FileDialog::new()
            .set_title("Add files to Batch")
            .pick_files()
        {
            self.pending.extend(files);
            self.page = 0;
        }
    }

    fn editor(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let count = self.rows.iter().filter(|r| r.changed()).count();
        p::header(ui, "Batch editor", |ui| {
            ui.add_enabled_ui(self.can_apply(), |ui| {
                if p::primary(ui, t, &format!("Review ({count})"))
                    .on_hover_text("Review changes  ·  Ctrl+Enter")
                    .clicked()
                {
                    self.confirm = Some(Command::Apply);
                }
            });
            ui.add_enabled_ui(self.ready() && !self.files.is_empty(), |ui| {
                if p::glyph_button(ui, "\u{e894}", "Clear file list").clicked() {
                    self.files.clear();
                    self.rows.clear();
                }
            });
            if ui
                .button("Add folder")
                .on_hover_text("Add the files directly inside one folder")
                .clicked()
                && let Some(folder) = rfd::FileDialog::new().pick_folder()
            {
                self.pending.push(folder);
            }
            if ui.button("Add files").on_hover_text("Ctrl+O").clicked() {
                self.add_files();
            }
            if self.rows.is_empty()
                && let Some(job) = &self.job
            {
                ui.spinner().on_hover_text(job.title);
            }
        });
        let width = (ui.available_width() * 0.36).clamp(282., 346.);
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
                let previous = self.steps.clone();
                let capture = self
                    .rows
                    .get(self.selected)
                    .and_then(|row| row.clock.as_ref())
                    .map(|edit| edit.capture().before.as_str());
                rules(ui, t, &mut self.steps, capture);
                if previous != self.steps {
                    self.dirty();
                }
            });
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), height),
                Layout::top_down(Align::Min),
                |ui| {
                    if self.files.is_empty() {
                        ScrollArea::vertical()
                            .id_salt("recipes")
                            .show(ui, |ui| self.welcome(ui));
                    } else {
                        self.preview(ui);
                    }
                },
            );
        });
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::empty(
            ui,
            t,
            "\u{e8b7}",
            "Drop files or folders",
            "Build a rule list and compare the preview. Nothing changes until you confirm.",
        );
        p::panel(ui, t, |ui| {
            ui.label(p::section("Start with a recipe"));
            ui.label(p::small(t, "Choose a recipe to replace the current rules."));
            for (name, description, steps) in [
                (
                    "Camera clock",
                    "Correct JPEG capture dates  ·  Copies in Corrected",
                    vec![
                        Rule::Clock(Clock::default()),
                        Rule::Organize(Group::Folder("Corrected".into())),
                    ],
                ),
                (
                    "Web images",
                    "Fit to 1600 px  ·  WebP  ·  Export folder",
                    vec![
                        Rule::Resize {
                            width: 1600,
                            height: 1600,
                            fit: true,
                        },
                        Rule::Convert(Format::WebP),
                        Rule::Organize(Group::Folder("Export".into())),
                    ],
                ),
                (
                    "Sort by type",
                    "Group documents, media and archives into folders",
                    vec![Rule::Organize(Group::Kind)],
                ),
                (
                    "Number a series",
                    "Append -001, -002, -003 in file list order",
                    vec![Rule::Number {
                        start: 1,
                        digits: 3,
                        append: true,
                    }],
                ),
            ] {
                if p::item(ui, t, name, description, false).clicked() {
                    self.steps = steps.into_iter().map(Into::into).collect();
                    self.dirty();
                }
            }
        });
    }

    fn preview(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let conflicts = self.rows.iter().filter(|r| r.issue.is_some()).count();
        let skipped = self.rows.iter().filter(|r| r.skipped.is_some()).count();
        let clock = self
            .steps
            .iter()
            .any(|s| s.enabled && matches!(s.rule, Rule::Clock(_)));
        let mut action = None;
        let ready = self.ready();
        ui.horizontal(|ui| {
            ui.label(p::section("Live preview"));
            if !ready {
                ui.spinner().on_hover_text("Updating preview");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if p::glyph_button(ui, "\u{e72c}", "Refresh preview  ·  F5").clicked() {
                    self.dirty();
                }
                if conflicts > 0 {
                    ui.colored_label(t.danger, format!("{conflicts} blocked"));
                } else if skipped > 0 {
                    ui.colored_label(t.warning, format!("{skipped} skipped"));
                } else {
                    p::badge(ui, t, &format!("{} files", self.files.len()));
                }
            });
        });
        fn cells<'a>(
            before: &'a str,
            after: &'a str,
            status: &'a str,
        ) -> [(&'a str, f32, Align); 3] {
            [
                (before, 0.39, Align::Min),
                (after, 0.38, Align::Min),
                (status, 0.23, Align::Center),
            ]
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 3.;
            if clock {
                ui.label(p::small(t, "Capture time   ·   camera → corrected copy"));
            } else {
                p::row(ui, t, &cells("Before", "After", "Action"), true, false);
            }
            let height = (ui.available_height() - 156.).max(66.);
            ScrollArea::vertical()
                .id_salt(("preview", clock))
                .max_height(height)
                .auto_shrink([false, false])
                .show_rows(
                    ui,
                    if clock { 62. } else { p::ROW },
                    self.rows.len(),
                    |ui, range| {
                        for i in range {
                            let row = &self.rows[i];
                            let status = if row.issue.is_some() {
                                "Blocked"
                            } else if row.skipped.is_some() {
                                "Skipped"
                            } else if row.is_copy() {
                                "Copy"
                            } else if !row.changed() {
                                "Skip"
                            } else if row.target.parent() != row.source.parent() {
                                "Move"
                            } else {
                                "Rename"
                            };
                            let mut color = t;
                            if row.issue.is_some() {
                                color.ink = t.danger;
                            } else if row.skipped.is_some() {
                                color.ink = t.warning;
                            }
                            let before = row.name();
                            let after = row.relative();
                            let reason = row.issue.as_deref().or(row.skipped.as_deref());
                            let response = if clock {
                                let detail = match (&row.clock, reason) {
                                    (Some(edit), Some(reason)) => {
                                        format!("{}  ·  {reason}", edit.capture().before)
                                    }
                                    (Some(edit), None) => {
                                        let capture = edit.capture();
                                        format!("{}  →  {}", capture.before, capture.after)
                                    }
                                    (None, reason) => reason.unwrap_or("Reading EXIF…").to_owned(),
                                };
                                p::item(
                                    ui,
                                    color,
                                    &format!("{before}   ·   {status}"),
                                    &detail,
                                    self.selected == i,
                                )
                            } else {
                                p::row(
                                    ui,
                                    color,
                                    &cells(&before, &after, status),
                                    false,
                                    self.selected == i,
                                )
                            }
                            .on_hover_text(format!(
                                "{}\n{}\n{}\n{}",
                                row.source.display(),
                                row.target.display(),
                                reason.unwrap_or("Right-click for actions"),
                                row.clock
                                    .as_ref()
                                    .map(clock::Edit::details)
                                    .unwrap_or_default(),
                            ));
                            if response.clicked() || response.secondary_clicked() {
                                self.selected = i;
                            }
                            response.context_menu(|ui| {
                                if ui.button("Copy original path").clicked() {
                                    ui.ctx().copy_text(row.source.display().to_string());
                                    ui.close();
                                }
                                if ui.button("Copy output path").clicked() {
                                    ui.ctx().copy_text(row.target.display().to_string());
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(ready, Button::new("Remove from list"))
                                    .clicked()
                                {
                                    action = Some((i, Edit::Remove));
                                    ui.close();
                                }
                            });
                        }
                    },
                );
        });
        if let Some(row) = self.rows.get(self.selected) {
            p::panel(ui, t, |ui| {
                ui.spacing_mut().item_spacing.y = 5.;
                ui.horizontal(|ui| {
                    ui.label(p::section(format!("File {}", self.selected + 1)));
                    if let Some(edit) = &row.clock {
                        ui.menu_button("All dates", |ui| {
                            ui.set_max_width(420.);
                            for change in &edit.changes {
                                ui.label(change.description());
                            }
                        });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(ready, |ui| {
                            if let Some(edit) = controls(ui, self.selected, self.rows.len()) {
                                action = Some((self.selected, edit));
                            }
                        });
                    });
                });
                let description = match (&row.issue, &row.skipped, &row.clock, &row.image) {
                    (Some(issue), ..) => RichText::new(issue).color(t.danger),
                    (_, Some(reason), ..) => RichText::new(reason).color(t.warning),
                    (_, _, Some(edit), _) => RichText::new(format!(
                        "{} EXIF date(s)   ·   {}   ·   JPEG copy",
                        edit.changes.len(),
                        clock::describe(edit.offset)
                    ))
                    .color(t.accent),
                    (_, _, _, Some(image)) => {
                        let (w, h) = image.before;
                        let (x, y) = image.after();
                        RichText::new(format!(
                            "{w} × {h}  →  {x} × {y}   ·   {} copy",
                            image.format.extension().to_uppercase()
                        ))
                        .color(t.accent)
                    }
                    _ => p::small(
                        t,
                        format!(
                            "{}   ·   {}",
                            p::bytes(row.stamp.map_or(0, |s| s.size)),
                            row.source.display()
                        ),
                    ),
                };
                ui.add(Label::new(description.clone()).truncate())
                    .on_hover_text(description.text());
                let full = row.target.display().to_string();
                ui.add(Label::new(&full).truncate()).on_hover_text(full);
            });
        }
        if let Some((i, edit)) = action {
            self.selected = edit.apply(&mut self.files, i);
            self.dirty();
        }
    }

    fn history(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Undo history", |ui| {
            if p::glyph_button(ui, "\u{e72c}", "Refresh history").clicked() {
                self.reload = true;
            }
            ui.add_enabled_ui(self.ready() && !self.runs.is_empty(), |ui| {
                if p::primary(ui, t, "Undo batch").clicked() {
                    self.confirm = Some(Command::Undo);
                }
                if ui.button("Forget").clicked() {
                    self.confirm = Some(Command::Forget);
                }
            });
        });
        if self.runs.is_empty() {
            p::empty(
                ui,
                t,
                "\u{e81c}",
                "No changes to undo",
                "Successful changes appear here, even after restarting Batch.",
            );
            return;
        }
        p::panel(ui, t, |ui| {
            ui.horizontal(|ui| {
                ComboBox::from_id_salt("runs")
                    .selected_text(&self.runs[self.run].label)
                    .width(260.)
                    .show_ui(ui, |ui| {
                        for (i, run) in self.runs.iter().enumerate() {
                            ui.selectable_value(
                                &mut self.run,
                                i,
                                format!("{}  ·  {} files", run.label, run.records.len()),
                            );
                        }
                    });
                p::badge(
                    ui,
                    t,
                    &format!("{} changes", self.runs[self.run].records.len()),
                );
            });
            ui.label(p::small(t, "Undo checks file identity and content. Changed results or occupied originals are left in place."));
        });
        let records = &self.runs[self.run].records;
        ScrollArea::vertical()
            .id_salt(self.run)
            .show_rows(ui, 62., records.len(), |ui, range| {
                for i in range {
                    let record = &records[i].1;
                    let operation = if record.is_copy() {
                        "Remove copy"
                    } else {
                        "Restore"
                    };
                    let detail = format!("{operation}   ·   {}", record.source.display());
                    let result = record.target.display().to_string();
                    let r = p::item(ui, t, &result, &detail, false)
                        .on_hover_text(format!("{result}\n{detail}"));
                    r.context_menu(|ui| {
                        if ui.button("Copy output path").clicked() {
                            ui.ctx().copy_text(result);
                            ui.close();
                        }
                    });
                }
            });
    }

    fn dialogs(&mut self, ctx: &Context) {
        let t = self.shell.t;
        if let Some(command) = self.confirm {
            let mut accept = false;
            if p::dialog(ctx, t, command.label(), |ui| {
                match command {
                    Command::Apply => {
                        let copies = self
                            .rows
                            .iter()
                            .filter(|r| r.changed() && r.is_copy())
                            .count();
                        if let Some(edit) = self
                            .rows
                            .iter()
                            .filter(|r| r.changed())
                            .find_map(|r| r.clock.as_ref())
                        {
                            let skipped = self.rows.iter().filter(|r| r.skipped.is_some()).count();
                            ui.label(format!(
                                "Create {copies} corrected JPEG copies? {skipped} skipped."
                            ));
                            ui.label(format!("Apply {} to DateTimeOriginal and each present DateTimeDigitized and DateTime. No pixel re-encoding or time-zone conversion.", clock::describe(edit.offset)));
                            let sample = edit.capture();
                            ui.label(p::small(
                                t,
                                format!("First capture: {} → {}", sample.before, sample.after),
                            ));
                        } else {
                            let moves = self.rows.iter().filter(|r| r.changed()).count() - copies;
                            ui.label(format!(
                                "Rename or move {moves} files and create {copies} image copies?"
                            ));
                        }
                        ui.label("Image originals stay in place. Files are never overwritten. Successful changes are recorded individually for undo.");
                    }
                    Command::Undo => {
                        let run = &self.runs[self.run];
                        ui.label(&run.label);
                        ui.label(format!("Reverse {} changes? This restores moved files and removes unchanged generated copies. Conflicts are skipped.",run.records.len()));
                    }
                    Command::Forget => {
                        ui.label("Permanently forget this batch’s undo records? Your files will not change.");
                    }
                }
                ui.horizontal(|ui| {
                    accept = p::primary(ui, t, command.label()).clicked();
                    accept || ui.button("Cancel").clicked()
                })
                .inner
            }) {
                self.confirm = None;
                if accept {
                    self.execute(ctx, command);
                }
            }
        } else if !self.errors.is_empty()
            && p::dialog(ctx, t, "Some changes could not be made", |ui| {
                ScrollArea::vertical().max_height(260.).show(ui, |ui| {
                    for error in &self.errors {
                        ui.colored_label(t.danger, error);
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("Copy details").clicked() {
                        ctx.copy_text(self.errors.join("\n"));
                    }
                    p::primary(ui, t, "Close").clicked()
                })
                .inner
            })
        {
            self.errors.clear();
        }
    }
}

impl eframe::App for Batch {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.pump(ctx);
        let changing = self.job.as_ref().is_some_and(|j| j.command.is_some());
        if changing && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.job
                .as_ref()
                .unwrap()
                .cancel
                .store(true, Ordering::Relaxed);
            self.shell
                .notice("Stopping after the current file. Close again when finished.");
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &[("\u{e8a5}", "Batch editor"), ("\u{e81c}", "Undo history")],
            "Ctrl+O   Add files\nCtrl+Enter   Review",
        );
        if !changing && self.confirm.is_none() && self.errors.is_empty() {
            let dropped = p::dropped(ctx);
            if !dropped.is_empty() {
                self.page = 0;
                self.pending.extend(dropped);
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
                self.add_files();
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
                self.dirty();
                self.reload = true;
            }
            if self.page == 0
                && self.can_apply()
                && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter))
            {
                self.confirm = Some(Command::Apply);
            }
            if self.ready()
                && !ctx.wants_keyboard_input()
                && !self.runs.is_empty()
                && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Z))
            {
                self.run = 0;
                self.page = 1;
                self.confirm = Some(Command::Undo);
            }
        }
        let t = self.shell.t;
        p::body(t).show(ctx, |ui| {
            if let Some(job) = &self.job
                && job.command.is_some()
            {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(job.title);
                    if ui.button("Stop").clicked() {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                    ui.add(Label::new(p::small(t, &job.last.1)).truncate());
                });
                p::meter(ui, t, job.last.0, t.accent);
            }
            ui.add_enabled_ui(!changing, |ui| {
                if self.page == 0 {
                    self.editor(ui);
                } else {
                    self.history(ui);
                }
            });
        });
        self.dialogs(ctx);
        if !self.pending.is_empty() || self.refresh.is_some() || self.reload {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        self.shell.finish(ctx);
    }
}

enum Edit {
    Up,
    Down,
    Remove,
}

impl Edit {
    fn apply<T>(self, list: &mut Vec<T>, i: usize) -> usize {
        match self {
            Self::Up => {
                list.swap(i, i - 1);
                i - 1
            }
            Self::Down => {
                list.swap(i, i + 1);
                i + 1
            }
            Self::Remove => {
                list.remove(i);
                i.min(list.len().saturating_sub(1))
            }
        }
    }
}

fn controls(ui: &mut Ui, index: usize, len: usize) -> Option<Edit> {
    ui.spacing_mut().item_spacing.x = 3.;
    if p::glyph_button(ui, "\u{e711}", "Remove from list").clicked() {
        return Some(Edit::Remove);
    }
    if ui
        .add_enabled_ui(index + 1 < len, |ui| {
            p::glyph_button(ui, "\u{e70d}", "Move later").clicked()
        })
        .inner
    {
        return Some(Edit::Down);
    }
    if ui
        .add_enabled_ui(index > 0, |ui| {
            p::glyph_button(ui, "\u{e70e}", "Move earlier").clicked()
        })
        .inner
    {
        return Some(Edit::Up);
    }
    None
}

fn affix() -> Rule {
    Rule::Affix {
        prefix: String::new(),
        suffix: String::new(),
    }
}

fn rule_name(rule: &Rule) -> &'static str {
    match rule {
        Rule::Affix { .. } => "Add text",
        Rule::Replace { .. } => "Replace",
        Rule::Number { .. } => "Number",
        Rule::Case { .. } => "Letter case",
        Rule::Resize { .. } => "Resize",
        Rule::Convert(_) => "Convert",
        Rule::Organize(_) => "Organize",
        Rule::Clock(_) => "Camera clock",
    }
}

fn rules(ui: &mut Ui, t: Palette, steps: &mut Vec<Step>, capture: Option<&str>) {
    ui.horizontal(|ui| {
        ui.label(p::section("Rules"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(steps.len() < plan::MAX_RULES, |ui| {
                ui.menu_button("+ Add rule", |ui| {
                    for rule in [
                        Rule::Clock(Clock::default()),
                        affix(),
                        Rule::Replace {
                            find: String::new(),
                            with: String::new(),
                        },
                        Rule::Number {
                            start: 1,
                            digits: 3,
                            append: true,
                        },
                        Rule::Case { upper: false },
                        Rule::Resize {
                            width: 1600,
                            height: 1600,
                            fit: true,
                        },
                        Rule::Convert(Format::Png),
                        Rule::Organize(Group::Extension),
                    ] {
                        if ui.button(rule_name(&rule)).clicked() {
                            steps.push(rule.into());
                            ui.close();
                        }
                    }
                });
            });
        });
    });
    ui.label(p::small(t, "Applied from top to bottom"));
    let len = steps.len();
    let mut action = None;
    ScrollArea::vertical()
        .id_salt("rules")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, step) in steps.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    p::card(t).inner_margin(Margin::same(10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 6.;
                        ui.spacing_mut().interact_size.y = 28.;
                        ui.horizontal(|ui| {
                            ui.checkbox(
                                &mut step.enabled,
                                format!("{}  {}", i + 1, rule_name(&step.rule)),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if let Some(edit) = controls(ui, i, len) {
                                    action = Some((i, edit));
                                }
                            });
                        });
                        if step.enabled {
                            edit_rule(ui, t, &mut step.rule, capture);
                        }
                    });
                });
            }
        });
    if let Some((i, edit)) = action {
        edit.apply(steps, i);
    }
}

fn field(ui: &mut Ui, value: &mut String, hint: &str) {
    ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .char_limit(255)
            .desired_width(ui.available_width()),
    );
}

fn edit_clock(ui: &mut Ui, t: Palette, clock: &mut Clock, capture: Option<&str>) {
    ui.horizontal(|ui| {
        ui.selectable_value(&mut clock.pair, false, "Offset");
        ui.selectable_value(&mut clock.pair, true, "Time pair");
    });
    if clock.pair {
        for (label, value) in [
            ("Camera showed", &mut clock.recorded),
            ("Correct time", &mut clock.actual),
        ] {
            ui.horizontal(|ui| {
                ui.label(label);
                if ui
                    .add_enabled(capture.is_some(), Button::new("Use selected").small())
                    .on_hover_text("Read the selected row’s DateTimeOriginal")
                    .clicked()
                    && let Some(time) = capture
                {
                    *value = time.to_owned();
                }
            });
            field(ui, value, "YYYY-MM-DD HH:MM:SS");
        }
        ui.label(p::small(
            t,
            "Correct minus camera. Remove any reference-only photo from the list.",
        ));
    } else {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut clock.earlier, false, "Later  +");
            ui.selectable_value(&mut clock.earlier, true, "Earlier  −");
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                DragValue::new(&mut clock.days)
                    .range(0..=3_652_058)
                    .suffix(" d"),
            );
            ui.add(DragValue::new(&mut clock.hours).range(0..=23).suffix(" h"));
            ui.add(
                DragValue::new(&mut clock.minutes)
                    .range(0..=59)
                    .suffix(" m"),
            );
            ui.add(
                DragValue::new(&mut clock.seconds)
                    .range(0..=59)
                    .suffix(" s"),
            );
        });
    }
    match clock.offset() {
        Ok(0) => ui.colored_label(t.warning, "Set a correction to make copies."),
        Ok(seconds) => ui.colored_label(t.accent, clock::describe(seconds)),
        Err(e) => ui.colored_label(t.warning, format!("{e:#}")),
    };
    ui.label(p::small(t, "JPEG copies only. Shifts capture and related EXIF dates, not time zones. Unsafe or missing dates are skipped."));
}

fn edit_rule(ui: &mut Ui, t: Palette, rule: &mut Rule, capture: Option<&str>) {
    match rule {
        Rule::Clock(clock) => edit_clock(ui, t, clock, capture),
        Rule::Affix { prefix, suffix } => {
            field(ui, prefix, "Prefix");
            field(ui, suffix, "Suffix before extension");
        }
        Rule::Replace { find, with } => {
            field(ui, find, "Find (case-sensitive)");
            field(ui, with, "Replace with");
        }
        Rule::Number {
            start,
            digits,
            append,
        } => {
            ui.horizontal(|ui| {
                ui.label("Start");
                ui.add(DragValue::new(start).range(0..=999_999));
                ui.label("Digits");
                ui.add(DragValue::new(digits).range(1..=9));
            });
            ui.checkbox(append, "Append to current name");
        }
        Rule::Case { upper } => {
            ui.horizontal(|ui| {
                ui.selectable_value(upper, false, "lowercase");
                ui.selectable_value(upper, true, "UPPERCASE");
            });
        }
        Rule::Resize { width, height, fit } => {
            ui.horizontal(|ui| {
                ui.add(DragValue::new(width).range(1..=plan::MAX_EDGE).speed(4));
                ui.label("×");
                ui.add(DragValue::new(height).range(1..=plan::MAX_EDGE).speed(4));
                ui.label("px");
            });
            ui.checkbox(fit, "Fit inside, never enlarge")
                .on_hover_text("Turn off for an exact size, stretching if needed.");
            ui.label(p::small(t, "Writes a new image copy"));
        }
        Rule::Convert(format) => {
            ComboBox::from_id_salt("format")
                .width(ui.available_width())
                .selected_text(format.extension().to_uppercase())
                .show_ui(ui, |ui| {
                    for value in [Format::Png, Format::Jpeg, Format::WebP, Format::Bmp] {
                        ui.selectable_value(format, value, value.extension().to_uppercase());
                    }
                });
            ui.label(p::small(t, "Writes a new image copy"));
        }
        Rule::Organize(group) => {
            let label = |g: &Group| match g {
                Group::Extension => "By extension",
                Group::Kind => "By file type",
                Group::Month => "By modified month (UTC)",
                Group::Folder(_) => "Custom folder",
            };
            ComboBox::from_id_salt("folder")
                .width(ui.available_width())
                .selected_text(label(group))
                .show_ui(ui, |ui| {
                    for g in [
                        Group::Extension,
                        Group::Kind,
                        Group::Month,
                        Group::Folder(String::new()),
                    ] {
                        if ui
                            .selectable_label(label(group) == label(&g), label(&g))
                            .clicked()
                            && label(group) != label(&g)
                        {
                            *group = g;
                        }
                    }
                });
            if let Group::Folder(folder) = group {
                field(ui, folder, "Folder name");
            }
        }
    }
}
