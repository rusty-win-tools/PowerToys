mod restart;
mod scan;

use pulse_ui::{self as ui, Latest, Palette, Shell, eframe, egui::*};
use restart::Id as ProcessId;
use scan::{Progress, Report};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub fn open() {
    pulse_ui::run("Lock", |cc, shell| {
        let mut app = Lock {
            shell,
            page: 0,
            roots: Vec::new(),
            picker: None,
            job: None,
            report: Report::default(),
            updated: None,
            auto: false,
            filter: String::new(),
            in_use_only: false,
            process: None,
            file: 0,
        };
        app.add(&cc.egui_ctx, std::env::args_os().skip(3).map(PathBuf::from));
        app
    });
}

enum Update {
    Progress(Progress),
    Finished(Report),
}

struct Job {
    messages: Arc<Latest<Update>>,
    cancelled: Arc<AtomicBool>,
    progress: Progress,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

struct Lock {
    shell: Shell,
    page: usize,
    roots: Vec<PathBuf>,
    picker: Option<Arc<Latest<Vec<PathBuf>>>>,
    job: Option<Job>,
    report: Report,
    updated: Option<Instant>,
    auto: bool,
    filter: String,
    in_use_only: bool,
    process: Option<ProcessId>,
    file: usize,
}

impl Lock {
    fn add(&mut self, ctx: &Context, paths: impl IntoIterator<Item = PathBuf>) {
        let before = self.roots.len();
        self.roots.extend(paths);
        if self.roots.len() == before {
            return;
        }
        let mut known = HashSet::new();
        self.roots.retain(|path| known.insert(path.clone()));
        self.page = 0;
        self.reset(ctx);
    }

    fn reset(&mut self, ctx: &Context) {
        self.job = None;
        self.report = Report::default();
        self.filter.clear();
        self.updated = None;
        self.file = 0;
        self.process = None;
        self.in_use_only = false;
        self.scan(ctx);
    }

    fn scan(&mut self, ctx: &Context) {
        if self.job.is_some() || self.roots.is_empty() {
            return;
        }
        let job = Job {
            messages: Latest::new(ctx),
            progress: Progress::Starting,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        let messages = job.messages.clone();
        let cancelled = job.cancelled.clone();
        let roots = self.roots.clone();
        let result = thread::Builder::new()
            .name("Inspect".into())
            .spawn(move || {
                let mut last = Instant::now();
                let report = scan::run(&roots, |progress| {
                    if last.elapsed() >= Duration::from_millis(120) {
                        messages.post(Update::Progress(progress));
                        last = Instant::now();
                    }
                    !cancelled.load(Ordering::Relaxed)
                });
                messages.post(Update::Finished(report));
            });
        match result {
            Ok(_) => self.job = Some(job),
            Err(e) => {
                self.auto = false;
                self.updated = Some(Instant::now());
                self.report.issue(format!("Could not start the scan: {e}"));
            }
        }
    }

    fn pick(&mut self, ctx: &Context, folder: bool) {
        if self.picker.is_some() {
            return;
        }
        let picker = Latest::new(ctx);
        let sender = picker.clone();
        let result = thread::Builder::new().name("Select".into()).spawn(move || {
            let dialog = rfd::FileDialog::new();
            let paths = if folder {
                dialog.pick_folders()
            } else {
                dialog.pick_files()
            };
            sender.post(paths.unwrap_or_default());
        });
        match result {
            Ok(_) => self.picker = Some(picker),
            Err(e) => self.shell.notice(format!("Could not open the picker: {e}")),
        }
    }

    fn poll(&mut self, ctx: &Context) {
        if let Some(paths) = self.picker.as_ref().and_then(|p| p.take()) {
            self.picker = None;
            self.add(ctx, paths);
        }
        if let Some(job) = &mut self.job {
            match job.messages.take() {
                Some(Update::Finished(next)) => {
                    if next.stopped || job.cancelled.load(Ordering::Relaxed) {
                        self.auto = false;
                    }
                    self.job = None;
                    self.file = self
                        .report
                        .files
                        .get(self.file)
                        .and_then(|old| next.files.iter().position(|new| new.path == old.path))
                        .unwrap_or(0);
                    self.report = next;
                    self.updated = Some(Instant::now());
                }
                Some(Update::Progress(p)) => job.progress = p,
                None => {}
            }
        }
        if self.auto
            && self.job.is_none()
            && let Some(time) = self.updated
        {
            let wait = Duration::from_secs(10).saturating_sub(time.elapsed());
            if wait.is_zero() {
                self.scan(ctx);
            } else {
                ctx.request_repaint_after(wait);
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, ctx: &Context) {
        let t = self.shell.t;
        let heading = ["File locks", "Checked files", "Selection"][self.page];
        ui::header(ui, heading, |ui| {
            ui.add_enabled_ui(self.picker.is_none(), |ui| {
                if ui::primary(ui, t, "Add files")
                    .on_hover_text("Ctrl+O")
                    .clicked()
                {
                    self.pick(ctx, false);
                }
                if ui
                    .button("Add folder")
                    .on_hover_text("Ctrl+Shift+O")
                    .clicked()
                {
                    self.pick(ctx, true);
                }
            });
            if let Some(job) = &self.job {
                if ui.button("Stop").on_hover_text("Esc").clicked() {
                    job.cancelled.store(true, Ordering::Relaxed);
                }
            } else if ui
                .add_enabled(!self.roots.is_empty(), Button::new("Refresh"))
                .on_hover_text("F5")
                .clicked()
            {
                self.scan(ctx);
            }
            if ui
                .add_enabled(!self.roots.is_empty(), Button::new("Clear"))
                .on_hover_text("Clear selection and results; never deletes files")
                .clicked()
            {
                self.roots.clear();
                self.reset(ctx);
            }
        });
    }

    fn status(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui::panel(ui, t, |ui| {
            ui.horizontal(|ui| {
                if let Some(job) = &self.job {
                    ui.spinner();
                    let text = match job.progress {
                        Progress::Starting => "Starting scan…".to_string(),
                        Progress::Collecting(n) => format!("Finding files … {n} found"),
                        Progress::Checking { done, total } => {
                            format!("Checking {done} of {total} files")
                        }
                    };
                    ui.label(text);
                    if self.updated.is_some() {
                        ui.label(ui::small(t, "Showing last results"));
                    }
                } else {
                    let r = &self.report;
                    ui::badge(ui, t, &format!("Processes: {}", r.processes.len()));
                    ui.label(format!(
                        "{} in use   ·   {} checked",
                        r.in_use,
                        r.files.len()
                    ));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.checkbox(&mut self.auto, "Refresh every 10 s").changed() {
                        ui.ctx().request_repaint();
                    }
                });
            });
            if let Some(Job {
                progress: Progress::Checking { done, total },
                ..
            }) = self.job
            {
                ui::meter(ui, t, done as f32 / total as f32, t.accent);
            }
            if self.report.stopped || self.report.issue_count > 0 {
                ui.horizontal_wrapped(|ui| {
                    let why = if self.report.stopped {
                        "Scan stopped"
                    } else {
                        "Partial scan"
                    };
                    ui.colored_label(
                        t.warning,
                        format!("{why}   ·   Issues: {}", self.report.issue_count),
                    );
                    if self.page != 2 && ui.link("Review selection").clicked() {
                        self.page = 2;
                    }
                });
            }
        });
    }

    fn processes(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let r = &self.report;
        if r.processes.is_empty() {
            let (title, detail) = if r.files.is_empty() {
                (
                    "No files checked",
                    "Review the selection and scan issues, or add regular files.",
                )
            } else {
                (
                    "No processes reported",
                    "Restart Manager did not report an owner for the checked files. Other kinds of locks may still exist.",
                )
            };
            ui::empty(ui, t, "\u{e890}", title, detail);
            ui.horizontal(|ui| {
                if ui.button("Review selection").clicked() {
                    self.page = 2;
                }
                if !r.files.is_empty() && ui.button("Show checked files").clicked() {
                    self.page = 1;
                    self.filter.clear();
                }
            });
            return;
        }
        ui::filter_bar(
            ui,
            t,
            &mut self.filter,
            "Search process, PID, executable or service",
            "Processes",
        );
        let mut filter = ui::TextFilter::new(&self.filter);
        let visible: Vec<_> = r
            .processes
            .iter()
            .filter_map(|(&id, usage)| {
                let p = &usage.process;
                (filter.matches(&p.name)
                    || filter.matches(&id.pid.to_string())
                    || p.image.as_deref().is_some_and(|s| filter.matches(s))
                    || p.services.iter().any(|s| filter.matches(s)))
                .then_some(id)
            })
            .collect();
        if !self.process.is_some_and(|id| visible.contains(&id)) {
            self.process = visible.first().copied();
        }
        ui.columns(2, |cols| {
            let Some(mut active) = self.process else {
                cols[0].label(ui::small(t, "No matching processes."));
                return;
            };
            list(&mut cols[0], "processes", visible.len(), |ui, i| {
                let id = visible[i];
                let usage = &r.processes[&id];
                let detail = format!(
                    "PID {}   ·   {}   ·   Files: {}",
                    id.pid,
                    usage.process.kind,
                    usage.files.len()
                );
                let response = ui::item(ui, t, &usage.process.name, &detail, active == id);
                if response.clicked() {
                    active = id;
                    self.process = Some(id);
                }
                response.context_menu(|ui| {
                    copy_menu(ui, "Copy PID", &id.pid.to_string());
                    if let Some(path) = &usage.process.image {
                        copy_menu(ui, "Copy executable path", path);
                    }
                });
            });
            let usage = &r.processes[&active];
            let p = &usage.process;
            ScrollArea::vertical()
                .id_salt(("process", active))
                .show(&mut cols[1], |ui| {
                    ui::panel(ui, t, |ui| {
                        ui.label(ui::section(&p.name));
                        ui.horizontal(|ui| {
                            ui::badge(ui, t, p.kind);
                            if ui
                                .button(format!("PID {}", active.pid))
                                .on_hover_text("Copy PID")
                                .clicked()
                            {
                                ui.ctx().copy_text(active.pid.to_string());
                                self.shell.notice("PID copied");
                            }
                        });
                        if let Some(path) = &p.image {
                            copy_field(ui, &mut self.shell, "Executable", path);
                        } else {
                            ui.label(ui::small(
                                t,
                                "Executable unavailable · protected or no longer running",
                            ));
                        }
                        if !p.services.is_empty() {
                            ui.label(format!("Services: {}", p.services.join(", ")));
                        }
                        ui.label(ui::small(t, p.advice));
                        ui.separator();
                        ui.label(ui::section(format!("Open files ({})", usage.files.len())));
                        list(ui, "open-files", usage.files.len(), |ui, i| {
                            let index = usage.files[i];
                            let path = &r.files[index].path;
                            let row =
                                ui::item(ui, t, filename(path), path, false).on_hover_text(path);
                            row.context_menu(|ui| copy_menu(ui, "Copy file path", path));
                            if row.clicked() {
                                self.file = index;
                                self.page = 1;
                                self.filter.clear();
                            }
                        });
                    });
                });
        });
    }

    fn files(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let r = &self.report;
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.in_use_only, "In use only");
            ui::filter_bar(ui, t, &mut self.filter, "Search file name or path", "Files");
        });
        let mut filter = ui::TextFilter::new(&self.filter);
        let visible: Vec<_> = r
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                ((!self.in_use_only || !f.users.is_empty()) && filter.matches(&f.path)).then_some(i)
            })
            .collect();
        let Some(&first) = visible.first() else {
            ui::empty(
                ui,
                t,
                "\u{e8a5}",
                "No matching files",
                "Change the filter or review your selection.",
            );
            return;
        };
        if !visible.contains(&self.file) {
            self.file = first;
        }
        ui.columns(2, |cols| {
            list(&mut cols[0], "files", visible.len(), |ui, i| {
                let index = visible[i];
                let f = &r.files[index];
                let label = if f.users.is_empty() {
                    "No owner reported".into()
                } else {
                    format!("In use · Processes: {}", f.users.len())
                };
                let row = ui::item(
                    ui,
                    t,
                    filename(&f.path),
                    &format!("{label}   ·   {}", f.path),
                    index == self.file,
                )
                .on_hover_text(&f.path);
                if row.clicked() {
                    self.file = index;
                }
                row.context_menu(|ui| copy_menu(ui, "Copy file path", &f.path));
            });
            let f = &r.files[self.file];
            ScrollArea::vertical()
                .id_salt(("file", self.file))
                .show(&mut cols[1], |ui| {
                    ui::panel(ui, t, |ui| {
                        ui.label(ui::section(filename(&f.path)));
                        copy_field(ui, &mut self.shell, "File path", &f.path);
                        ui.separator();
                        if f.users.is_empty() {
                            ui.label("No process reported by Restart Manager.");
                            ui.label(ui::small(
                                t,
                                "This does not rule out other locks or access restrictions.",
                            ));
                        } else {
                            ui.label(ui::section("Using this file"));
                            for &id in &f.users {
                                let p = &r.processes[&id].process;
                                let row = ui::item(
                                    ui,
                                    t,
                                    &p.name,
                                    &format!("PID {}   ·   {}", id.pid, p.kind),
                                    false,
                                );
                                if row.clicked() {
                                    self.page = 0;
                                    self.process = Some(id);
                                    self.filter.clear();
                                }
                                row.context_menu(|ui| {
                                    copy_menu(ui, "Copy PID", &id.pid.to_string())
                                });
                            }
                        }
                    });
                });
        });
    }

    fn selection(&mut self, ui: &mut Ui, ctx: &Context) {
        let t = self.shell.t;
        let mut remove = None;
        ScrollArea::vertical().id_salt("selection").show(ui, |ui| {
            ui::panel(ui, t, |ui| {
                ui.label(ui::section(format!("Scan issues ({})", self.report.issue_count)));
                if self.report.stopped {
                    ui.colored_label(t.warning, "Stopped before completion. Refresh to run a full scan.");
                }
                for message in &self.report.issues {
                    ui.add(Label::new(RichText::new(message).color(t.warning)).wrap());
                }
                if self.report.issue_count > self.report.issues.len() {
                    ui.label(ui::small(t, "Only the first 32 issues are listed."));
                }
                ui.label(ui::small(t, "Folders are scanned recursively. Links and reparse points are skipped. Only regular files can be checked."));
            });
            ui::panel(ui, t, |ui| {
                ui.label(ui::section(format!("Files and folders ({})", self.roots.len())));
                for (index, path) in self.roots.iter().enumerate() {
                    let path = path.display().to_string();
                    ui.horizontal(|ui| {
                        if ui::glyph_button(ui, "\u{e711}", "Remove from selection").clicked() {
                            remove = Some(index);
                        }
                        ui.add(Label::new(&path).truncate()).on_hover_text(&path)
                            .context_menu(|ui| copy_menu(ui, "Copy path", &path));
                    });
                }
            });
        });
        if let Some(index) = remove {
            self.roots.remove(index);
            self.reset(ctx);
        }
    }
}

fn filename(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
}

fn list(ui: &mut Ui, id: &str, count: usize, mut row: impl FnMut(&mut Ui, usize)) {
    ScrollArea::vertical()
        .id_salt(id)
        .max_height(ui.available_height().max(152.))
        .show_rows(ui, 62., count, |ui, range| {
            for i in range {
                row(ui, i);
            }
        });
}

fn copy_menu(ui: &mut Ui, label: &str, value: &str) {
    if ui.button(label).clicked() {
        ui.ctx().copy_text(value.to_owned());
        ui.close();
    }
}

fn copy_field(ui: &mut Ui, shell: &mut Shell, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(ui::small(shell.t, label));
        if ui::glyph_button(ui, "\u{e8c8}", "Copy path").clicked() {
            ui.ctx().copy_text(value.to_owned());
            shell.notice("Path copied");
        }
    });
    ui.add(Label::new(value).wrap().selectable(true))
        .context_menu(|ui| copy_menu(ui, "Copy path", value));
}

impl eframe::App for Lock {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll(ctx);
        self.add(ctx, ui::dropped(ctx));
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::O)) {
            self.pick(ctx, true);
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
            self.pick(ctx, false);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
            self.scan(ctx);
        }
        if !ctx.wants_keyboard_input()
            && ctx.input(|i| i.key_pressed(Key::Escape))
            && let Some(job) = &self.job
        {
            job.cancelled.store(true, Ordering::Relaxed);
        }
        let previous = self.page;
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e9d9}", "Processes"),
                ("\u{e8a5}", "Files"),
                ("\u{e8b7}", "Selection"),
            ],
            "Ctrl+O  Add files\nCtrl+Shift+O  Add folders\nF5  Refresh",
        );
        if self.page != previous {
            self.filter.clear();
        }
        let t = self.shell.t;
        ui::body(t).show(ctx, |ui| {
            self.toolbar(ui, ctx);
            if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                ui::empty(
                    ui,
                    t,
                    "\u{e8e5}",
                    "Drop to add to the scan",
                    "Files and folders are inspected without changing them.",
                );
            } else if self.roots.is_empty() {
                welcome(ui, t);
            } else {
                self.status(ui);
                match self.page {
                    2 => self.selection(ui, ctx),
                    _ if self.updated.is_none() => ui::empty(
                        ui,
                        t,
                        "\u{e721}",
                        "Looking for open files",
                        "Checking your selection with Windows Restart Manager.",
                    ),
                    1 => self.files(ui),
                    _ => self.processes(ui),
                }
            }
        });
        self.shell.finish(ctx);
    }
}

fn welcome(ui: &mut Ui, t: Palette) {
    ui::empty(
        ui,
        t,
        "\u{e72e}",
        "Which app has your file open?",
        "Drop files or folders here, or use the buttons above. Folders include files in subfolders.",
    );
    ui::panel(ui, t, |ui| {
        ui.label(ui::section("Inspect without interrupting"));
        ui.label("See which processes Windows Restart Manager reports, then inspect their paths, PIDs and open files.");
        ui.label(ui::small(t, "Save your work and close the document normally. Lock never ends a process or forces a file closed."));
    });
}
