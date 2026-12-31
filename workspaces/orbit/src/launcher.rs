use crate::{
    Assignments, browser_keys,
    desktop::Window,
    favorites::{self, FILE, Favorite, Hit, Library, MAX_FAVORITES, MAX_LABEL, Review},
    restore,
};
use pulse_ui::{self as p, egui::*};
use std::{path::Path, sync::mpsc};

struct Draft {
    old: Option<usize>,
    app: Favorite,
    position: usize,
    focus: bool,
    removing: bool,
}

enum Pane {
    List,
    Edit(Draft),
    Review { review: Review, shown: bool },
}

enum Action {
    Pick,
    Edit(usize),
    Save,
    Remove,
    Open(Hit),
    Launch,
    Cancel,
}

enum Update {
    Picked(Option<Favorite>),
    Checked(Review),
    Started,
}

struct Job {
    text: &'static str,
    reply: mpsc::Receiver<Result<Update, String>>,
    dismissed: bool,
}

pub struct Launcher {
    library: Library,
    read_error: Option<String>,
    error: Option<String>,
    pane: Pane,
    job: Option<Job>,
    focus: bool,
    selected: Option<(usize, Option<isize>)>,
}

impl Launcher {
    pub fn load(dir: &Path) -> Self {
        let (library, read_error) = match Library::load(dir) {
            Ok(library) => (library, None),
            Err(e) => (Library::default(), Some(e)),
        };
        Self {
            library,
            read_error,
            error: None,
            pane: Pane::List,
            job: None,
            focus: true,
            selected: None,
        }
    }

    pub fn leave(&mut self) {
        if let Some(job) = &mut self.job {
            job.dismissed = true;
        }
        self.pane = Pane::List;
        self.selected = None;
        self.focus = true;
        self.error = None;
    }

    pub fn back(&mut self) -> bool {
        if self.job.is_some() {
            return true;
        }
        if let Pane::Edit(draft) = &mut self.pane
            && draft.removing
        {
            draft.removing = false;
            return true;
        }
        if matches!(self.pane, Pane::List) && self.error.is_none() {
            return false;
        }
        self.pane = Pane::List;
        self.focus = true;
        self.error = None;
        true
    }

    fn submit(
        &mut self,
        ctx: &Context,
        text: &'static str,
        work: impl FnOnce() -> Result<Update, String> + Send + 'static,
    ) {
        let (send, reply) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        self.error = None;
        match std::thread::Builder::new()
            .name("Quick launch".into())
            .spawn(move || {
                let _ = send.send(work());
                ctx.request_repaint();
            }) {
            Ok(_) => {
                self.job = Some(Job {
                    text,
                    reply,
                    dismissed: false,
                })
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn poll(&mut self, shell: &mut p::Shell) -> bool {
        let Some(job) = &self.job else { return false };
        let result = match job.reply.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err("Quick launch interrupted. Please try again.".into()),
        };
        let dismissed = job.dismissed;
        self.job = None;
        self.focus = true;
        match result {
            Ok(Update::Started) => {
                shell.notice("Application started.");
                return true;
            }
            Err(error) => {
                if dismissed {
                    shell.notice(error);
                } else {
                    self.error = Some(error);
                }
                return true;
            }
            _ if dismissed => {}
            Ok(Update::Picked(Some(mut app))) => {
                if let Pane::Edit(draft) = &mut self.pane {
                    app.label.clone_from(&draft.app.label);
                    draft.app = app;
                    draft.focus = true;
                } else {
                    self.edit(None, app);
                }
            }
            Ok(Update::Picked(None)) => {}
            Ok(Update::Checked(review)) => {
                self.pane = Pane::Review {
                    review,
                    shown: false,
                }
            }
        }
        false
    }

    fn edit(&mut self, old: Option<usize>, app: Favorite) {
        self.error = None;
        self.pane = Pane::Edit(Draft {
            old,
            app,
            position: old.unwrap_or(self.library.entries().len()) + 1,
            focus: true,
            removing: false,
        });
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        shell: &mut p::Shell,
        owner: isize,
        windows: &[Window],
        groups: &Assignments,
        query: &mut String,
    ) -> Option<usize> {
        let t = shell.t;
        let mut add = false;
        p::header(ui, "Quick launch", |ui| {
            if self.read_error.is_none() && self.job.is_none() && matches!(self.pane, Pane::List) {
                ui.add_enabled_ui(self.library.entries().len() < MAX_FAVORITES, |ui| {
                    add = p::primary(ui, t, "Add .exe…")
                        .on_hover_text("Choose a trusted desktop app   Ctrl+N")
                        .clicked();
                });
            }
        });
        if let Some(error) = &self.read_error {
            let mut retry = false;
            ScrollArea::vertical().show(ui, |ui| {
                p::panel(ui, t, |ui| {
                    ui.label(p::section("Favorites unavailable"));
                    ui.colored_label(t.warning, error);
                    ui.add(
                        Label::new(format!(
                            "Repair or rename {}. Orbit won't overwrite this file.",
                            shell.dir.join(FILE).display()
                        ))
                        .wrap(),
                    );
                    retry = ui.button("Reload favorites").clicked();
                })
            });
            if retry {
                *self = Self::load(&shell.dir);
            }
            return None;
        }
        if let Some(job) = &self.job {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(job.text);
            });
            return None;
        }
        if let Some(error) = &self.error {
            ui.colored_label(t.warning, error);
            if ui.button("Reload favorites").clicked() {
                *self = Self::load(&shell.dir);
                return None;
            }
        }
        let entries = self.library.entries();
        let action = match &mut self.pane {
            Pane::List
                if add
                    || (entries.len() < MAX_FAVORITES
                        && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::N))) =>
            {
                Some(Action::Pick)
            }
            Pane::List => self.list(ui, t, windows, groups, query),
            Pane::Edit(draft) => edit(ui, t, entries, draft),
            Pane::Review { review, shown } => {
                let action = review_launch(ui, t, review.app(), *shown);
                if !*shown {
                    *shown = true;
                    ui.ctx().request_repaint();
                }
                action
            }
        };
        let ctx = ui.ctx();
        match action? {
            Action::Pick => self.submit(ctx, "Choose a trusted local .exe…", move || {
                Favorite::pick(owner).map(Update::Picked)
            }),
            Action::Edit(index) => self.edit(Some(index), self.library.entries()[index].clone()),
            Action::Cancel => {
                self.back();
            }
            change @ (Action::Save | Action::Remove) => {
                let Pane::Edit(draft) = &self.pane else {
                    return None;
                };
                let replacement = if matches!(change, Action::Save) {
                    let mut app = draft.app.clone();
                    app.label = app.label.trim().into();
                    Some((draft.position - 1, app))
                } else {
                    None
                };
                let selected = replacement.as_ref().map(|(i, _)| (*i, None));
                match self.library.save(&shell.dir, draft.old, replacement) {
                    Ok(()) => {
                        self.pane = Pane::List;
                        self.error = None;
                        self.focus = true;
                        self.selected = selected;
                        query.clear();
                        shell.notice("Favorites updated.");
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            Action::Open(hit) => {
                if let Some(index) = hit.window {
                    return Some(index);
                }
                if let Err(e) = self.library.unchanged(&shell.dir) {
                    self.error = Some(e);
                    return None;
                }
                let app = self.library.entries()[hit.favorite].clone();
                self.submit(
                    ctx,
                    "Checking the application and running copies…",
                    move || Review::prepare(app).map(Update::Checked),
                );
            }
            Action::Launch => {
                if let Pane::Review {
                    review,
                    shown: true,
                } = std::mem::replace(&mut self.pane, Pane::List)
                {
                    if let Err(e) = self.library.unchanged(&shell.dir) {
                        self.error = Some(e);
                        return None;
                    }
                    self.submit(
                        ctx,
                        "Rechecking and starting the application…",
                        move || restore::start_favorite(review).map(|_| Update::Started),
                    );
                }
            }
        }
        None
    }

    fn list(
        &mut self,
        ui: &mut Ui,
        t: p::Palette,
        windows: &[Window],
        groups: &Assignments,
        query: &mut String,
    ) -> Option<Action> {
        let entries = self.library.entries();
        let search = p::filter_bar(
            ui,
            t,
            query,
            "Find a favorite, app group or window   Ctrl+F",
            &format!("{} favorites", entries.len()),
        );
        let mut moved = self.focus || search.changed();
        if self.focus {
            search.request_focus();
            self.focus = false;
        }
        let hits = favorites::search(entries, windows, groups, query);
        if hits.is_empty() {
            self.selected = None;
            if entries.is_empty() {
                p::empty(
                    ui,
                    t,
                    "\u{e734}",
                    "Keep your tools close",
                    "Use Add .exe to choose a desktop app you trust. Orbit switches to open windows and asks before starting a missing app.",
                );
            } else {
                if ui.button("Clear search").clicked() {
                    query.clear();
                    self.focus = true;
                }
                p::empty(
                    ui,
                    t,
                    "\u{e721}",
                    "No matching favorites",
                    "Try a different label, application path or window title.",
                );
            }
            return None;
        }
        let identity = |hit: &Hit| (hit.favorite, hit.window.map(|i| windows[i].handle));
        let mut pos = if search.changed() {
            0
        } else {
            hits.iter()
                .position(|hit| Some(identity(hit)) == self.selected)
                .or_else(|| {
                    hits.iter()
                        .position(|hit| self.selected.is_some_and(|(i, _)| hit.favorite == i))
                })
                .unwrap_or(0)
        };
        let (delta, enter) = browser_keys(&search, 1);
        if delta != 0 {
            pos = (pos as isize + delta).rem_euclid(hits.len() as isize) as usize;
            moved = true;
            search.request_focus();
        }
        self.selected = Some(identity(&hits[pos]));
        let mut action = if ui.input(|i| i.key_pressed(Key::F2)) {
            Some(Action::Edit(hits[pos].favorite))
        } else if enter
            && (search.has_focus() || search.lost_focus() || ui.memory(|m| m.focused().is_none()))
        {
            Some(Action::Open(hits[pos]))
        } else {
            None
        };
        ui.label(p::small(
            t,
            "↑ ↓  Choose     Enter  Switch or review     F2  Edit     Ctrl+L  Windows",
        ));
        ScrollArea::vertical()
            .id_salt("favorites")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                for (i, hit) in hits.iter().enumerate() {
                    let app = &entries[hit.favorite];
                    let path = app.path().display();
                    let (title, detail) = if let Some(index) = hit.window {
                        let w = &windows[index];
                        (
                            format!("{}   /   {}", app.label, w.title),
                            format!(
                                "Switch   /   {}   /   {}{}",
                                w.screen,
                                w.desktop,
                                if w.minimized { "   /   Minimized" } else { "" }
                            ),
                        )
                    } else {
                        (app.label.clone(), format!("Launch…   /   {path}"))
                    };
                    ui.push_id(identity(hit), |ui| {
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 82.).max(80.);
                            let row = ui
                                .allocate_ui_with_layout(
                                    vec2(width, 0.),
                                    Layout::top_down(Align::Min),
                                    |ui| p::item(ui, t, &title, &detail, i == pos),
                                )
                                .inner
                                .on_hover_text(format!("{title}\n{path}"));
                            if i == pos && moved {
                                row.scroll_to_me(None);
                            }
                            if row.clicked() {
                                self.selected = Some(identity(hit));
                                action = Some(Action::Open(*hit));
                            }
                            if ui
                                .button("Edit…")
                                .on_hover_text("Rename, reorder, replace or remove")
                                .clicked()
                            {
                                self.selected = Some(identity(hit));
                                action = Some(Action::Edit(hit.favorite));
                            }
                        })
                    });
                }
            });
        action
    }
}

fn target(ui: &mut Ui, app: &Favorite) {
    ui.add(Label::new(RichText::new(app.path().display().to_string()).monospace()).wrap());
}

fn confirm_key(ui: &Ui) -> bool {
    ui.input(|i| {
        i.focused
            && i.events.iter().any(|event| {
                matches!(event,
                    Event::Key { key: Key::Enter, pressed: true, repeat: false, modifiers, .. }
                        if modifiers.ctrl && !modifiers.shift && !modifiers.alt
                )
            })
    })
}

fn edit(ui: &mut Ui, t: p::Palette, entries: &[Favorite], draft: &mut Draft) -> Option<Action> {
    let mut action = None;
    ScrollArea::vertical().id_salt("favorite-edit").show(ui, |ui| p::panel(ui, t, |ui| {
        if let Some(index) = draft.old && draft.removing {
            let app = &entries[index];
            ui.label(p::section("Remove favorite?"));
            ui.label(&app.label);
            target(ui, app);
            ui.label(p::small(t, "Only this favorite is removed. No files or windows will change."));
            ui.horizontal_wrapped(|ui| {
                if ui.button(RichText::new("Remove favorite").color(t.danger)).clicked() {
                    action = Some(Action::Remove);
                }
                if ui.button("Cancel").clicked() { action = Some(Action::Cancel); }
            });
            return;
        }
        ui.label(p::section(if draft.old.is_some() { "Edit favorite" } else { "New favorite" }));
        ui.label("Label");
        let label = ui.add(TextEdit::singleline(&mut draft.app.label)
            .hint_text("Favorite name")
            .char_limit(MAX_LABEL)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(10, 8)));
        let first_frame = draft.focus;
        if first_frame {
            label.request_focus();
            draft.focus = false;
            ui.ctx().request_repaint();
        }
        let count = entries.len() + usize::from(draft.old.is_none());
        if count > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Position {} of {count}", draft.position));
                if ui.add_enabled(draft.position > 1, Button::new("Move up")).clicked() {
                    draft.position -= 1;
                }
                if ui.add_enabled(draft.position < count, Button::new("Move down")).clicked() {
                    draft.position += 1;
                }
            });
        }
        ui.separator();
        ui.label("Application");
        target(ui, &draft.app);
        if ui.button("Choose .exe again…").clicked() { action = Some(Action::Pick); }
        ui.label(p::small(t, "Save only an app you trust. Saving never starts it. Choose the file again after an update."));
        ui.horizontal_wrapped(|ui| {
            let save = p::primary(ui, t, "Save favorite").on_hover_text("Ctrl+Enter");
            if !first_frame && (save.clicked() || confirm_key(ui)) {
                action = Some(Action::Save);
            }
            if ui.button("Cancel").clicked() { action = Some(Action::Cancel); }
            if draft.old.is_some() && ui.button("Remove…").clicked() {
                draft.removing = true;
            }
        });
    }));
    action
}

fn review_launch(ui: &mut Ui, t: p::Palette, app: &Favorite, shown: bool) -> Option<Action> {
    let mut action = None;
    ScrollArea::vertical().id_salt(("launch-review", app.path())).show(ui, |ui| p::panel(ui, t, |ui| {
        ui.label(p::section("Review launch"));
        ui.label(&app.label);
        target(ui, app);
        ui.label("Check the full path. Orbit will start this application once, without arguments, only if it is still missing and unchanged.");
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(shown, |ui| {
                let launch = p::primary(ui, t, "Launch once");
                if shown && (launch.clicked() || (ui.is_rect_visible(launch.rect) && confirm_key(ui))) {
                    action = Some(Action::Launch);
                }
            });
            if ui.button("Cancel").clicked() { action = Some(Action::Cancel); }
            ui.label(p::small(t, "Ctrl+Enter  Launch once     Esc  Cancel"));
        });
    }));
    action
}
