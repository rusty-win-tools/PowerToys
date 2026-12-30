use crate::{
    Assignments,
    project::{
        self, Approval, Bounds, Library, MAX_WINDOWS, Outcome, Plan, Report, Slot, State, Target,
    },
    restore::{self, Capture},
};
use pulse_ui::{self as p, egui::*};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
    sync::mpsc,
    time::Duration,
};

const FILE: &str = "projects-v1.json";

fn read(dir: &Path) -> Result<Library, String> {
    let file = match File::open(dir.join(FILE)) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Library::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(project::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    project::decode(&bytes)
}

struct Draft {
    name: String,
    choices: Vec<(bool, Slot)>,
    skipped: Vec<String>,
}

enum Pane {
    List,
    Draft(Draft),
    Preview(String, Plan),
    Remove(String),
    Results(String, Report),
}

enum Action {
    Save(String, Vec<Slot>),
    Review(String),
    Approve(String),
    Restore,
    ConfirmRemove(String),
    Remove(String),
    Back,
}

enum Update {
    Captured(Capture),
    Saved(Library),
    Preview(String, Plan),
    Picked(Option<Approval>),
    Complete(String, Report),
}

struct Job {
    text: &'static str,
    reply: mpsc::Receiver<Result<Update, String>>,
}

pub struct Projects {
    pub active: bool,
    library: Library,
    read_error: Option<String>,
    error: Option<String>,
    pane: Pane,
    job: Option<Job>,
}

impl Projects {
    pub fn load(dir: &Path) -> Self {
        let (library, read_error) = match read(dir) {
            Ok(library) => (library, None),
            Err(error) => (Library::new(), Some(error)),
        };
        Self {
            active: !library.is_empty() || read_error.is_some(),
            library,
            read_error,
            error: None,
            pane: Pane::List,
            job: None,
        }
    }

    fn submit(
        &mut self,
        ctx: &Context,
        text: &'static str,
        work: impl FnOnce() -> Result<Update, String> + Send + 'static,
    ) {
        self.error = None;
        let (send, reply) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        match std::thread::Builder::new()
            .name("Project".into())
            .spawn(move || {
                let _ = send.send(work());
                ctx.request_repaint();
            }) {
            Ok(_) => self.job = Some(Job { text, reply }),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn poll(&mut self, shell: &mut p::Shell) -> bool {
        let Some(job) = &self.job else { return false };
        let result = match job.reply.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err("Project operation interrupted. Please try again.".into()),
        };
        self.job = None;
        match result {
            Err(error) => self.error = Some(error),
            Ok(Update::Captured(capture)) => {
                self.pane = Pane::Draft(Draft {
                    name: String::new(),
                    choices: capture
                        .slots
                        .into_iter()
                        .map(|slot| (false, slot))
                        .collect(),
                    skipped: capture.skipped,
                });
            }
            Ok(Update::Saved(projects)) => {
                self.library = projects;
                self.pane = Pane::List;
                shell.notice("Saved projects updated.");
            }
            Ok(Update::Preview(name, plan)) => self.pane = Pane::Preview(name, plan),
            Ok(Update::Picked(approval)) => {
                if let (Pane::Preview(_, plan), Some(approval)) = (&mut self.pane, approval) {
                    plan.approve(approval);
                }
            }
            Ok(Update::Complete(name, report)) => {
                shell.notice("Restore finished. See Workspaces → Projects for the results.");
                self.pane = Pane::Results(name, report);
                return true;
            }
        }
        false
    }

    pub fn back(&mut self) -> bool {
        if !self.active {
            return false;
        }
        if self.job.is_some() {
            return true;
        }
        if matches!(self.pane, Pane::List) {
            return false;
        }
        self.error = None;
        self.pane = Pane::List;
        true
    }

    pub fn can_capture(&self) -> bool {
        self.read_error.is_none()
            && self.job.is_none()
            && matches!(self.pane, Pane::List | Pane::Results(_, _))
    }

    pub fn capture(&mut self, ctx: &Context) {
        self.active = true;
        if self.can_capture() {
            self.submit(ctx, "Reading the current desktop…", || {
                restore::on_desktop(restore::capture).map(Update::Captured)
            });
        }
    }

    fn save(&mut self, ctx: &Context, dir: &Path, library: Library) {
        let path = dir.join(FILE);
        self.submit(ctx, "Saving projects…", move || {
            let bytes = serde_json::to_vec(&library).map_err(|e| e.to_string())?;
            project::decode(&bytes)?;
            p::save(&path, bytes).map_err(|e| e.to_string())?;
            Ok(Update::Saved(library))
        });
    }

    pub fn tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.active, false, "App groups");
            ui.selectable_value(
                &mut self.active,
                true,
                format!("Projects ({})", self.library.len()),
            );
        });
    }

    pub fn show(&mut self, ui: &mut Ui, shell: &p::Shell, owner: isize, labels: &Assignments) {
        let t = shell.t;
        if let Some(error) = &self.read_error {
            p::empty(
                ui,
                t,
                "\u{e7ba}",
                "Projects file unavailable",
                &format!(
                    "{error}\nRepair or rename {} before saving. App groups remain available.",
                    shell.dir.join(FILE).display()
                ),
            );
            if ui.button("Try again").clicked() {
                *self = Self::load(&shell.dir);
                self.active = true;
            }
            return;
        }
        if let Some(job) = &self.job {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(job.text);
            });
            return;
        }
        if let Some(error) = &self.error {
            ui.colored_label(t.warning, error);
        }
        let action = match &mut self.pane {
            Pane::List => list(ui, t, &self.library),
            Pane::Draft(draft) => edit(ui, t, &self.library, labels, draft),
            Pane::Preview(name, plan) => preview(ui, t, name, plan),
            Pane::Results(name, report) => results(ui, t, name, report),
            Pane::Remove(name) => p::panel(ui, t, |ui| {
                ui.label(p::section("Remove saved project?"));
                ui.label(format!(
                    "Delete “{name}” from this PC? No windows or app groups will change."
                ));
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Remove project").color(t.danger))
                        .clicked()
                    {
                        Some(Action::Remove(name.clone()))
                    } else {
                        ui.button("Cancel").clicked().then_some(Action::Back)
                    }
                })
                .inner
            }),
        };
        let Some(action) = action else { return };
        let ctx = ui.ctx();
        match action {
            Action::Back => {
                self.back();
            }
            Action::ConfirmRemove(name) => self.pane = Pane::Remove(name),
            Action::Remove(name) => {
                let mut next = self.library.clone();
                next.remove(&name);
                self.save(ctx, &shell.dir, next);
            }
            Action::Save(name, slots) => {
                let mut next = self.library.clone();
                next.insert(name, slots);
                self.save(ctx, &shell.dir, next);
            }
            Action::Review(name) => {
                let slots = self.library[&name].clone();
                self.pane = Pane::List;
                self.submit(
                    ctx,
                    "Checking windows, displays and missing apps…",
                    move || {
                        restore::on_desktop(|desktop| Plan::review(desktop, slots))
                            .map(|plan| Update::Preview(name, plan))
                    },
                );
            }
            Action::Approve(image) => {
                self.submit(ctx, "Choose the matching local application…", move || {
                    restore::choose(owner, &image).map(Update::Picked)
                });
            }
            Action::Restore => {
                if let Pane::Preview(name, plan) = std::mem::replace(&mut self.pane, Pane::List) {
                    self.submit(
                        ctx,
                        "Restoring windows and waiting for approved applications…",
                        move || {
                            restore::on_desktop(|desktop| {
                                plan.restore(desktop, Duration::from_secs(8))
                            })
                            .map(|report| Update::Complete(name, report))
                        },
                    );
                }
            }
        }
    }
}

fn list(ui: &mut Ui, t: p::Palette, library: &Library) -> Option<Action> {
    if library.is_empty() {
        p::empty(
            ui,
            t,
            "\u{e8b7}",
            "Keep a project layout",
            "Arrange your windows, then choose Save project (Ctrl+Shift+S). Review the windows and any missing tools before restoring.",
        );
        return None;
    }
    ui.label(p::small(
        t,
        "Review a saved layout before moving windows. Nothing starts automatically.",
    ));
    let mut action = None;
    ScrollArea::vertical().id_salt("projects").show(ui, |ui| {
        for (name, slots) in library {
            ui.push_id(name, |ui| {
                p::panel(ui, t, |ui| {
                    ui.label(p::section(name));
                    let apps = slots
                        .iter()
                        .map(Slot::app)
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect::<Vec<_>>()
                        .join(", ");
                    ui.add(
                        Label::new(p::small(t, format!("{} windows   /   {apps}", slots.len())))
                            .truncate(),
                    )
                    .on_hover_text(apps);
                    ui.horizontal(|ui| {
                        if ui.button("Preview restore").clicked() {
                            action = Some(Action::Review(name.clone()));
                        }
                        if ui.button("Remove…").clicked() {
                            action = Some(Action::ConfirmRemove(name.clone()));
                        }
                    });
                })
            });
        }
    });
    action
}

fn geometry(screen: &str, b: Bounds, state: State) -> String {
    format!(
        "{screen}   /   {} × {} at {}, {}   /   {}",
        b.width,
        b.height,
        b.x,
        b.y,
        state.label()
    )
}

fn edit(
    ui: &mut Ui,
    t: p::Palette,
    library: &Library,
    labels: &Assignments,
    draft: &mut Draft,
) -> Option<Action> {
    let mut action = None;
    ui.label("Choose windows on this desktop. Titles, app paths and positions are saved locally.");
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut draft.name)
                .hint_text("Project name")
                .char_limit(48)
                .margin(Margin::symmetric(10, 8))
                .desired_width((ui.available_width() - 275.).max(150.)),
        );
        let name = draft.name.trim();
        let count = draft.choices.iter().filter(|(checked, _)| *checked).count();
        let label = if library.contains_key(name) {
            "Replace project"
        } else {
            "Save project"
        };
        if ui
            .add_enabled(
                !name.is_empty() && (1..=MAX_WINDOWS).contains(&count),
                Button::new(label),
            )
            .clicked()
        {
            action = Some(Action::Save(
                name.to_owned(),
                draft
                    .choices
                    .iter()
                    .filter(|(checked, _)| *checked)
                    .map(|(_, slot)| slot.clone())
                    .collect(),
            ));
        }
        if ui.button("Cancel").clicked() {
            action = Some(Action::Back);
        }
    });
    ui.horizontal_wrapped(|ui| {
        for (text, select) in [("Select all", true), ("Clear", false)] {
            if ui.button(text).clicked() {
                for (checked, _) in &mut draft.choices {
                    *checked = select;
                }
            }
        }
        if !labels.is_empty() {
            ui.menu_button("Use app group", |ui| {
                for label in labels.values().collect::<BTreeSet<_>>() {
                    if ui.button(label).clicked() {
                        for (checked, slot) in &mut draft.choices {
                            *checked = labels.get(&slot.image) == Some(label);
                        }
                        if draft.name.is_empty() {
                            draft.name.clone_from(label);
                        }
                        ui.close();
                    }
                }
            });
        }
        let count = draft.choices.iter().filter(|(checked, _)| *checked).count();
        ui.label(p::small(
            t,
            format!("{count} selected   /   {MAX_WINDOWS} maximum"),
        ));
    });
    ScrollArea::vertical().id_salt("capture").show(ui, |ui| {
        if !draft.skipped.is_empty() {
            ui.collapsing(
                format!("{} windows unavailable", draft.skipped.len()),
                |ui| {
                    for reason in &draft.skipped {
                        ui.label(p::small(t, reason));
                    }
                },
            );
        }
        if draft.choices.is_empty() {
            ui.label("No eligible windows here. Open a desktop app, then capture again.");
        }
        for (index, (checked, slot)) in draft.choices.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(checked, "");
                    let detail = format!(
                        "{}   /   {}",
                        slot.app(),
                        geometry(&slot.screen, slot.bounds, slot.state)
                    );
                    if p::item(ui, t, &slot.title, &detail, *checked)
                        .on_hover_text(format!("{}\n{}", slot.title, slot.image))
                        .clicked()
                    {
                        *checked = !*checked;
                    }
                })
            });
        }
    });
    action
}

fn reuse_picker(
    ui: &mut Ui,
    t: p::Palette,
    plan: &Plan,
    slot: &Slot,
    mut choice: Option<usize>,
) -> Option<usize> {
    let label = |id: usize| {
        let w = &plan.candidates[id];
        format!(
            "#{}   {}   /   PID {}   /   {}{}",
            id + 1,
            w.title,
            w.pid,
            w.screen,
            if w.minimized { "   /   Minimized" } else { "" }
        )
    };
    ui.horizontal(|ui| {
        ui.label("Reuse");
        ComboBox::from_id_salt("match")
            .width(ui.available_width())
            .truncate()
            .selected_text(choice.map_or_else(|| "Skip this window".to_owned(), label))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut choice, None, "Skip this window");
                for (id, w) in plan.candidates.iter().enumerate() {
                    if w.here && w.key == slot.image {
                        ui.selectable_value(&mut choice, Some(id), label(id));
                    }
                }
            });
    });
    if choice.is_some_and(|id| plan.candidates[id].title != slot.title) {
        ui.colored_label(
            t.warning,
            "Title changed. Check the selected window before restoring.",
        );
    } else if choice.is_none() {
        ui.label(p::small(
            t,
            "App already open. Select an existing window or skip; no duplicate will start.",
        ));
    }
    choice
}

fn preview(ui: &mut Ui, t: p::Palette, name: &str, plan: &mut Plan) -> Option<Action> {
    let (moves, starts) = plan.counts();
    let mut action = None;
    ui.label(p::section(format!("Review: {name}")));
    ui.label(p::small(t, "Choose one existing window per slot. Missing apps are skipped unless you choose their exact local .exe. Orbit passes no arguments or documents."));
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                moves + starts > 0,
                Button::new(if starts == 0 {
                    "Restore windows"
                } else {
                    "Restore and launch"
                }),
            )
            .clicked()
        {
            action = Some(Action::Restore);
        }
        if ui
            .button("Refresh preview")
            .on_hover_text("Recheck windows and discard launch approvals")
            .clicked()
        {
            action = Some(Action::Review(name.into()));
        }
        if ui.button("Cancel").clicked() {
            action = Some(Action::Back);
        }
        ui.label(format!("Reuse: {moves}   /   Start once: {starts}"));
    });
    let mut assignment = None;
    let mut revoke = None;
    let mut shown = BTreeSet::new();
    ScrollArea::vertical().id_salt(("review", name)).show(ui, |ui| {
        for (index, entry) in plan.entries.iter().enumerate() {
            let slot = &entry.slot;
            let dest = &entry.placement;
            ui.push_id(index, |ui| p::panel(ui, t, |ui| {
                let heading = format!("{}   /   {}", slot.app(), slot.title);
                ui.add(Label::new(p::section(&heading)).truncate()).on_hover_text(heading);
                ui.label(p::small(t, geometry(&dest.display.name, dest.bounds, dest.state)));
                if dest.fallback {
                    ui.colored_label(t.warning, format!("{} is missing. Using {} instead.", slot.screen, dest.display.name));
                }
                match &entry.target {
                    Target::Reuse(selected) => {
                        let choice = reuse_picker(ui, t, plan, slot, *selected);
                        if choice != *selected { assignment = Some((index, choice)); }
                    }
                    Target::Missing => {
                        ui.add(Label::new(format!("Missing: {}", slot.image)).wrap());
                        if !shown.insert(&slot.image) {
                            ui.label(p::small(t, "Shares the same launch choice. No extra instance will start."));
                        } else if let Some(path) = plan.approved(&slot.image) {
                            ui.add(Label::new(format!("Approved for this restore: {}", path.display())).wrap());
                            if ui.button("Don't launch").clicked() { revoke = Some(slot.image.clone()); }
                        } else if ui.button("Choose .exe to approve…").clicked() {
                            action = Some(Action::Approve(slot.image.clone()));
                        }
                    }
                    Target::Blocked(reason) => {
                        ui.colored_label(t.warning, reason);
                        ui.add(Label::new(p::small(t, &slot.image)).wrap());
                    }
                }
            }));
        }
    });
    if let Some((index, choice)) = assignment {
        plan.assign(index, choice);
    }
    if let Some(image) = revoke {
        plan.revoke(&image);
    }
    action
}

fn results(ui: &mut Ui, t: p::Palette, name: &str, report: &Report) -> Option<Action> {
    let mut action = None;
    let moved = report
        .results
        .iter()
        .filter(|(_, outcome)| matches!(outcome, Outcome::Restored(_)))
        .count();
    ui.label(p::section(format!("Restore results: {name}")));
    ui.horizontal_wrapped(|ui| {
        if ui.button("Done").clicked() {
            action = Some(Action::Back);
        }
        if ui.button("Preview again").clicked() {
            action = Some(Action::Review(name.into()));
        }
        ui.label(format!(
            "{moved} of {} restored   /   {} apps started",
            report.results.len(),
            report.started
        ));
    });
    ScrollArea::vertical().id_salt("results").show(ui, |ui| {
        for (title, outcome) in &report.results {
            p::panel(ui, t, |ui| {
                ui.add(Label::new(title).truncate()).on_hover_text(title);
                match outcome {
                    Outcome::Restored(text) => {
                        ui.colored_label(t.accent, format!("Restored   /   {text}"))
                    }
                    Outcome::Skipped(text) => {
                        ui.label(p::small(t, format!("Skipped   /   {text}")))
                    }
                    Outcome::Failed(text) => ui.colored_label(t.warning, text),
                };
            });
        }
    });
    action
}
