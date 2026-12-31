mod desk;
mod native;
mod restore;
#[cfg(test)]
mod tests;

use anyhow::Result;
use desk::{Desk, Difference, Snapshot, connections, differences};
use native::Desktop;
use pulse_ui::{
    Latest, Palette, Shell, eframe,
    egui::{self, *},
};
use restore::{LIBRARY, Machine, RECOVERY, Report, Scan};
use std::{
    collections::VecDeque,
    fs,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

pub fn open() {
    pulse_ui::run("Dock", |cc, shell| Dock::new(shell, &cc.egui_ctx));
}

#[derive(Clone, Copy)]
enum Job {
    Scan,
    Apply,
}

enum Prompt {
    Save {
        name: String,
        focus: bool,
    },
    Remove(bool),
    Review {
        undo: bool,
        choices: Vec<Difference>,
    },
}

struct Dock {
    shell: Shell,
    page: usize,
    tab: usize,
    filter: String,
    saved: Vec<Snapshot>,
    selected: usize,
    point: Option<Desk>,
    storage_error: Option<String>,
    live: Option<Scan>,
    events: VecDeque<String>,
    watch: bool,
    due: Instant,
    fallback: Option<String>,
    prompt: Option<Prompt>,
    worker: Arc<Latest<Result<Report>>>,
    busy: Option<Job>,
    error: Option<String>,
    report: Vec<String>,
}

impl Dock {
    fn new(shell: Shell, ctx: &Context) -> Self {
        let mut app = Self {
            shell,
            page: 0,
            tab: 0,
            filter: String::new(),
            saved: vec![],
            selected: 0,
            point: None,
            storage_error: None,
            live: None,
            events: VecDeque::new(),
            watch: false,
            due: Instant::now(),
            fallback: None,
            prompt: None,
            worker: Latest::new(ctx),
            busy: None,
            error: None,
            report: vec![],
        };
        app.reload();
        app
    }

    fn reload(&mut self) {
        let dir = &self.shell.dir;
        let mut errors = vec![];
        match restore::library(dir) {
            Ok(saved) => self.saved = saved,
            Err(e) => errors.push(format!("{LIBRARY}: {e:#}")),
        }
        match restore::recovery(dir) {
            Ok(point) => self.point = point,
            Err(e) => errors.push(format!("{RECOVERY}: {e:#}")),
        }
        self.selected = self.selected.min(self.saved.len().saturating_sub(1));
        self.storage_error = (!errors.is_empty()).then(|| {
            format!(
                "Storage is read-only. Check {} and reopen Dock. {}",
                dir.display(),
                errors.join(" · ")
            )
        });
    }

    fn run(&mut self, job: Job, task: impl FnOnce() -> Result<Report> + Send + 'static) {
        if self.busy.is_some() {
            return;
        }
        self.error = None;
        self.busy = Some(job);
        let output = Arc::clone(&self.worker);
        if let Err(e) = thread::Builder::new()
            .name("Desk inventory".into())
            .spawn(move || output.post(task()))
        {
            self.busy = None;
            self.watch = false;
            self.error = Some(e.to_string());
        }
    }

    fn scan(&mut self) {
        self.run(Job::Scan, || {
            Ok(Report {
                scan: Some(Desktop.scan()?),
                messages: vec![],
            })
        });
    }

    fn receive(&mut self) {
        let Some(result) = self.worker.take() else {
            return;
        };
        self.busy = None;
        self.due = Instant::now() + Duration::from_secs(10);
        match result {
            Err(e) => {
                self.watch = false;
                self.error = Some(format!("{e:#}"));
            }
            Ok(report) => {
                if !report.messages.is_empty() {
                    self.reload();
                    self.report = report.messages;
                }
                if let (Some(previous), Some(scan)) = (&self.live, &report.scan) {
                    let changes = connections(&previous.desk, &scan.desk, &self.saved);
                    if let Some(event) = changes.first() {
                        self.shell.notice(event);
                    }
                    for event in changes {
                        self.events
                            .push_front(format!("{} · {event}", scan.desk.time));
                    }
                    self.events.truncate(24);
                    if previous.desk.displays != scan.desk.displays {
                        self.fallback = None;
                    }
                }
                self.live = report.scan;
            }
        }
    }

    fn replace(&mut self, saved: Vec<Snapshot>, selected: usize) {
        match restore::save(&self.shell.dir.join(LIBRARY), &saved) {
            Ok(()) => {
                self.saved = saved;
                self.selected = selected;
                self.page = 1;
                self.fallback = None;
                self.shell.notice("Saved desks updated.");
            }
            Err(e) => self.shell.notice(format!("{e:#}")),
        }
    }

    fn prompt(&mut self, ctx: &Context) {
        let Some(mut prompt) = self.prompt.take() else {
            return;
        };
        let t = self.shell.t;
        let heading = match prompt {
            Prompt::Save { .. } => "Save this scan",
            Prompt::Remove(true) => "Forget restore point?",
            Prompt::Remove(false) => "Remove saved desk?",
            Prompt::Review { undo: true, .. } => "Review rollback",
            Prompt::Review { undo: false, .. } => "Review changes",
        };
        let close = pulse_ui::dialog(ctx, t, heading, |ui| match &mut prompt {
            Prompt::Save { name, focus } => {
                let Some(scan) = &self.live else { return true };
                ui.label(format!("Scan from {}. Saves titles, app paths, placements, device IDs and audio status locally.", scan.desk.time));
                let input = ui.add(
                    TextEdit::singleline(name)
                        .hint_text("Name this desk")
                        .char_limit(60)
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(focus) {
                    input.request_focus();
                }
                let name = name.trim();
                let existing = self
                    .saved
                    .iter()
                    .position(|s| s.name.to_lowercase() == name.to_lowercase());
                let label = if existing.is_some() {
                    "Replace this snapshot"
                } else {
                    "Save snapshot"
                };
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!name.is_empty(), Button::new(label))
                        .clicked()
                    {
                        let Some(scan) = &self.live else { return true };
                        let mut saved = self.saved.clone();
                        let snapshot = Snapshot {
                            name: name.to_owned(),
                            desk: scan.desk.clone(),
                        };
                        let index = existing.unwrap_or(saved.len());
                        if let Some(s) = saved.get_mut(index) {
                            *s = snapshot;
                        } else {
                            saved.push(snapshot);
                        }
                        self.replace(saved, index);
                        true
                    } else {
                        ui.button("Cancel").clicked()
                    }
                })
                .inner
            }
            Prompt::Remove(undo) => {
                let name = if *undo {
                    "the last restore point"
                } else {
                    &self.saved[self.selected].name
                };
                ui.label(format!("Delete {name} from Dock? This cannot be undone. No system settings will change."));
                ui.horizontal(|ui| {
                    if ui.button("Remove").clicked() {
                        if *undo {
                            match fs::remove_file(self.shell.dir.join(RECOVERY)) {
                                Ok(()) => self.point = None,
                                Err(e) => self.shell.notice(e.to_string()),
                            }
                        } else {
                            let mut saved = self.saved.clone();
                            saved.remove(self.selected);
                            self.replace(saved, self.selected.saturating_sub(1));
                        }
                        true
                    } else {
                        ui.button("Cancel").clicked()
                    }
                })
                .inner
            }
            Prompt::Review { undo, choices } => {
                ui.label(if *undo {
                    "Only selected settings will be rolled back. The point stays available."
                } else {
                    "A new restore point for these settings will replace any previous point."
                });
                ui.label(pulse_ui::small(t, "Maximizing can bring apps forward. Check playback levels before increasing volume."));
                ScrollArea::vertical()
                    .max_height(ctx.content_rect().height() * 0.43)
                    .show(ui, |ui| {
                        for row in choices.iter_mut() {
                            ui.checkbox(&mut row.selected, row.label.as_str());
                            ui.label(pulse_ui::small(t, &row.detail));
                            ui.separator();
                        }
                    });
                let count = choices.iter().filter(|c| c.selected).count();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(count > 0, Button::new(format!("Apply selected ({count})")))
                        .clicked()
                    {
                        let Some(live) = &self.live else { return true };
                        let displays = live.desk.displays.clone();
                        let actions: Vec<_> = choices
                            .iter()
                            .filter(|c| c.selected)
                            .filter_map(|c| c.action.clone())
                            .collect();
                        let path = self.shell.dir.join(RECOVERY);
                        let undo = *undo;
                        self.report.clear();
                        self.run(Job::Apply, move || {
                            restore::execute(&Desktop, &displays, &actions, |point| {
                                if undo {
                                    Ok(())
                                } else {
                                    restore::save(&path, point)
                                }
                            })
                        });
                        true
                    } else {
                        ui.button("Cancel").clicked()
                    }
                })
                .inner
            }
        });
        if !close {
            self.prompt = Some(prompt);
        }
    }

    fn summary(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let Some(scan) = &self.live else {
            pulse_ui::empty(
                ui,
                t,
                "\u{e7f4}",
                "Take the first reading",
                "Scan to inspect displays, titled windows, audio endpoints and present peripherals. Nothing is saved until you name a snapshot.",
            );
            return;
        };
        let live = &scan.desk;
        map(ui, t, live);
        if !self.saved.is_empty() {
            pulse_ui::panel(ui, t, |ui| {
                ui.label(pulse_ui::section("Recognized hardware"));
                for (i, snapshot) in self.saved.iter().enumerate() {
                    if pulse_ui::item(
                        ui,
                        t,
                        &snapshot.name,
                        &snapshot.desk.presence(live),
                        i == self.selected,
                    )
                    .on_hover_text("Compare with this snapshot")
                    .clicked()
                    {
                        self.selected = i;
                        self.fallback = None;
                        self.page = 1;
                    }
                }
            });
        }
        if let Some(first) = self.events.front() {
            ui.collapsing(format!("Recent changes · {first}"), |ui| {
                for event in &self.events {
                    ui.label(pulse_ui::small(t, event));
                }
            });
        }
        pulse_ui::panel(ui, t, |ui| {
            let titles = [
                format!("Displays  {}", live.displays.len()),
                format!("Windows  {}", live.windows.len()),
                format!(
                    "Audio  {}",
                    live.audio
                        .as_ref()
                        .map_or_else(|| "—".into(), |v| v.len().to_string())
                ),
                format!(
                    "Peripherals  {}",
                    live.devices
                        .as_ref()
                        .map_or_else(|| "—".into(), |v| v.len().to_string())
                ),
            ];
            ui.horizontal_wrapped(|ui| {
                for (i, title) in titles.iter().enumerate() {
                    if ui.selectable_value(&mut self.tab, i, title).changed() {
                        self.filter.clear();
                    }
                }
            });
            let width = ui.available_width() - 32.;
            pulse_ui::search(
                ui,
                &mut self.filter,
                "Find a name, app or device ID  ·  Ctrl+F",
                width,
            );
            let mut filter = pulse_ui::TextFilter::new(&self.filter);
            let mut shown = 0;
            let mut add = |title: String, detail: String, identity: &str| {
                if filter.matches(&title) || filter.matches(&detail) || filter.matches(identity) {
                    ui.push_id(shown, |ui| {
                        ui.collapsing(title, |ui| {
                            ui.label(pulse_ui::small(t, identity));
                        });
                        ui.label(pulse_ui::small(t, detail));
                    });
                    shown += 1;
                }
            };
            match self.tab {
                0 => {
                    for (i, m) in live.displays.iter().enumerate() {
                        let identity = if m.identified() {
                            ""
                        } else {
                            " · unidentified port"
                        };
                        add(
                            format!("{}. {}", i + 1, m.label()),
                            format!("Work area {}×{}{identity}", m.work.w, m.work.h),
                            &m.id,
                        );
                    }
                }
                1 => {
                    for w in &live.windows {
                        add(
                            format!("{} · {}", w.app(), w.title),
                            w.position(live),
                            &format!("{}\n{}", w.path, w.class),
                        );
                    }
                }
                2 => {
                    for a in live.audio.iter().flatten() {
                        add(a.name.clone(), a.status(), &a.id);
                    }
                }
                _ => {
                    for p in live.devices.iter().flatten() {
                        add(p.name.clone(), p.class.clone(), &p.id);
                    }
                }
            }
            if shown == 0 {
                ui.label(pulse_ui::small(
                    t,
                    "No entries to show. Check the filter or scan status.",
                ));
            }
        });
    }

    fn compare(&mut self, ui: &mut Ui, undo: bool) {
        let t = self.shell.t;
        if !undo && !self.saved.is_empty() {
            let selected = self.selected;
            ComboBox::from_label("Saved desk")
                .selected_text(&self.saved[selected].name)
                .show_ui(ui, |ui| {
                    for (index, s) in self.saved.iter().enumerate() {
                        ui.selectable_value(&mut self.selected, index, &s.name);
                    }
                });
            if selected != self.selected {
                self.fallback = None;
            }
        }
        let saved = if undo {
            self.point.as_ref()
        } else {
            self.saved.get(self.selected).map(|s| &s.desk)
        };
        let Some(saved) = saved else {
            if undo {
                pulse_ui::empty(
                    ui,
                    t,
                    "\u{e7a7}",
                    "No restore point",
                    "Before applying a snapshot, Dock saves the selected windows and playback levels here.",
                );
            } else {
                pulse_ui::empty(
                    ui,
                    t,
                    "\u{e8b7}",
                    "No saved desks",
                    "Scan your desk, then save a named snapshot with Ctrl+S.",
                );
            }
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(pulse_ui::small(
                t,
                format!("Saved {} · {} windows", saved.time, saved.windows.len()),
            ));
            if ui
                .add_enabled(
                    self.storage_error.is_none(),
                    Button::new(if undo { "Forget point" } else { "Remove" }),
                )
                .clicked()
            {
                self.prompt = Some(Prompt::Remove(undo));
            }
        });
        let Some(live) = self.live.as_ref().map(|s| &s.desk) else {
            ui.label("Scan this desk to check what can be restored.");
            return;
        };
        pulse_ui::panel(ui, t, |ui| {
            if !undo {
                ui.label(pulse_ui::section(saved.presence(live)));
            }
            ui.label(pulse_ui::small(t, "Only reviewed window placements and playback levels can change. Hardware and default routes are read-only."));
            if saved
                .displays
                .iter()
                .any(|m| !m.identified() || live.display(&m.id).is_none())
            {
                let selected = self
                    .fallback
                    .as_ref()
                    .and_then(|id| live.displays.iter().position(|m| &m.id == id));
                ComboBox::from_label("Missing display windows")
                    .selected_text(selected.map_or_else(
                        || "Leave in place".into(),
                        |i| format!("Route to display {}", i + 1),
                    ))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.fallback, None, "Leave in place");
                        for (i, m) in live.displays.iter().enumerate() {
                            ui.selectable_value(
                                &mut self.fallback,
                                Some(m.id.clone()),
                                format!("{}. {}", i + 1, m.label()),
                            );
                        }
                    });
            }
        });
        let rows = differences(saved, live, self.fallback.as_deref(), undo);
        let count = rows.iter().filter(|r| r.action.is_some()).count();
        ui.horizontal_wrapped(|ui| {
            ui.label(pulse_ui::section(format!(
                "{count} restorable · {} notes",
                rows.len() - count
            )));
            if ui
                .add_enabled(
                    count > 0 && self.storage_error.is_none(),
                    Button::new(if undo {
                        "Review rollback…"
                    } else {
                        "Review changes…"
                    }),
                )
                .clicked()
            {
                self.prompt = Some(Prompt::Review {
                    undo,
                    choices: rows
                        .iter()
                        .filter(|r| r.action.is_some())
                        .cloned()
                        .collect(),
                });
            }
        });
        if rows.is_empty() {
            pulse_ui::empty(
                ui,
                t,
                "\u{e73e}",
                "No differences to act on",
                "Compared available IDs and saved placements. Extra open windows are never closed.",
            );
        }
        for row in &rows {
            pulse_ui::panel(ui, t, |ui| {
                let color = if row.action.is_some() {
                    t.accent
                } else {
                    t.warning
                };
                ui.label(RichText::new(&row.label).color(color).strong());
                ui.label(pulse_ui::small(t, &row.detail));
            });
        }
    }

    fn body(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let idle = self.busy.is_none();
        pulse_ui::header(ui, ["This desk", "Compare", "Recovery"][self.page], |ui| {
            ui.add_enabled_ui(idle, |ui| {
                if pulse_ui::primary(ui, t, "Scan now")
                    .on_hover_text("F5")
                    .clicked()
                {
                    self.scan();
                }
                if ui
                    .add_enabled(
                        self.live.is_some() && self.storage_error.is_none(),
                        Button::new("Save snapshot…"),
                    )
                    .on_hover_text("Ctrl+S")
                    .clicked()
                {
                    self.prompt = Some(Prompt::Save {
                        name: String::new(),
                        focus: true,
                    });
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut self.watch, "Watch every 10 s").changed() {
                self.due = Instant::now();
            }
            if let Some(job) = self.busy {
                ui.spinner();
                ui.label(match job {
                    Job::Scan => "Reading this desk…",
                    Job::Apply => "Checking and applying…",
                });
            } else if let Some(scan) = &self.live {
                ui.label(pulse_ui::small(t, format!("Last scan  {}", scan.desk.time)));
            }
        });
        ScrollArea::vertical()
            .id_salt(("content", self.page))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for error in [&self.storage_error, &self.error].into_iter().flatten() {
                    ui.colored_label(t.danger, error);
                }
                if let Some(scan) = &self.live {
                    for warning in &scan.warnings {
                        ui.colored_label(t.warning, warning);
                    }
                }
                if !self.report.is_empty() {
                    pulse_ui::panel(ui, t, |ui| {
                        for msg in &self.report {
                            ui.label(msg);
                        }
                        if ui.button("Dismiss result").clicked() {
                            self.report.clear();
                        }
                    });
                }
                ui.add_enabled_ui(self.busy.is_none(), |ui| {
                    if self.page == 0 {
                        self.summary(ui);
                    } else {
                        self.compare(ui, self.page == 2);
                    }
                });
            });
    }
}

impl eframe::App for Dock {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.receive();
        if matches!(self.busy, Some(Job::Apply)) && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.shell
                .notice("Wait for verification to finish, then close Dock.");
        }
        let before = self.page;
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e7f4}", "This desk"),
                ("\u{e8c8}", "Compare"),
                ("\u{e7a7}", "Recovery"),
            ],
            "F5   Scan\nCtrl+S   Save snapshot",
        );
        if self.page != before {
            self.fallback = None;
        }
        if self.prompt.is_none() && self.busy.is_none() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
                self.scan();
            } else if self.live.is_some()
                && self.storage_error.is_none()
                && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S))
            {
                self.prompt = Some(Prompt::Save {
                    name: String::new(),
                    focus: true,
                });
            }
        }
        pulse_ui::body(self.shell.t).show(ctx, |ui| self.body(ui));
        self.prompt(ctx);
        if self.watch && self.prompt.is_none() && self.busy.is_none() {
            let wait = self.due.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                self.scan();
            } else {
                ctx.request_repaint_after(wait);
            }
        }
        self.shell.finish(ctx);
    }
}

fn map(ui: &mut Ui, t: Palette, desk: &Desk) {
    let displays = &desk.displays;
    let left = displays
        .iter()
        .map(|m| m.bounds.x)
        .min()
        .unwrap_or_default();
    let top = displays
        .iter()
        .map(|m| m.bounds.y)
        .min()
        .unwrap_or_default();
    let right = displays
        .iter()
        .map(|m| m.bounds.x + m.bounds.w)
        .max()
        .unwrap_or_default();
    let bottom = displays
        .iter()
        .map(|m| m.bounds.y + m.bounds.h)
        .max()
        .unwrap_or_default();
    let size = vec2((right - left) as f32, (bottom - top) as f32);
    pulse_ui::panel(ui, t, |ui| {
        let scale = (ui.available_width() / size.x).min(148. / size.y);
        let (bounds, _) = ui.allocate_exact_size(vec2(ui.available_width(), 150.), Sense::hover());
        let origin = bounds.center() - size * scale / 2.;
        for (i, m) in displays.iter().enumerate() {
            let r = m.bounds;
            let panel = egui::Rect::from_min_size(
                origin + vec2((r.x - left) as f32, (r.y - top) as f32) * scale,
                vec2(r.w as f32, r.h as f32) * scale,
            )
            .shrink(2.);
            if !panel.is_positive() {
                continue;
            }
            let color = if m.primary { t.accent } else { t.sub };
            ui.painter()
                .rect_filled(panel, 8, if m.primary { t.hover } else { t.surface });
            ui.painter()
                .rect_stroke(panel, 8, Stroke::new(1.5_f32, color), StrokeKind::Inside);
            let label = if panel.width() > 120. && panel.height() > 70. {
                format!("Display {}\n{} × {}", i + 1, r.w, r.h)
            } else {
                (i + 1).to_string()
            };
            ui.painter()
                .with_clip_rect(panel.intersect(ui.clip_rect()))
                .text(
                    panel.center(),
                    Align2::CENTER_CENTER,
                    label,
                    pulse_ui::bold(15.),
                    color,
                );
            ui.interact(panel, ui.id().with(("display", i)), Sense::hover())
                .on_hover_text(m.label());
        }
        ui.label(pulse_ui::small(
            t,
            "Highlight = primary display. Windows are scaled to the available work area.",
        ));
    });
}
