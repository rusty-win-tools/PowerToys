mod platform;
mod session;
mod worker;

use chrono::{DateTime, Local, Utc};
use pulse_ui::{
    self as ui, Palette, Shell, eframe,
    egui::{self, Align, Context, Key, Label, Modifiers, RichText, ScrollArea, TextEdit, Ui},
};
use session::{Action, Guard, Limit, Now, Plan, Power, Process, Session};
use std::time::Duration;
use worker::{Command, Status, Worker};

pub fn open() {
    ui::run("Awake", |cc, shell| Awake {
        shell,
        worker: Worker::new(&cc.egui_ctx),
        setup: Setup::default(),
        page: 0,
        title: String::new(),
    });
}

struct Awake {
    shell: Shell,
    worker: Result<Worker, String>,
    setup: Setup,
    page: usize,
    title: String,
}

#[derive(PartialEq)]
enum Schedule {
    Timer,
    Until,
    Manual,
}

struct Setup {
    screen: bool,
    schedule: Schedule,
    minutes: String,
    until: String,
    guard: Guard,
    process: Option<Process>,
    picker: Option<String>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            screen: false,
            schedule: Schedule::Timer,
            minutes: "60".into(),
            until: (Utc::now() + Duration::from_secs(3600))
                .with_timezone(&Local)
                .format("%H:%M")
                .to_string(),
            guard: Guard::Reserve(20),
            process: None,
            picker: None,
        }
    }
}

fn mode(screen: bool) -> &'static str {
    if screen { "PC + screen" } else { "PC only" }
}

fn power_text(power: Power) -> String {
    let source = match power.plugged {
        None => "Power unknown",
        Some(true) => "Plugged in",
        Some(false) => "On battery",
    };
    match power.percent {
        Some(n) => format!("{source}  ·  {n}%"),
        None => source.into(),
    }
}

fn guard_text(guard: Guard) -> String {
    match guard {
        Guard::Off => "No battery rule".into(),
        Guard::PluggedIn => "Stop if unplugged".into(),
        Guard::Reserve(n) => format!("Stop at {n}% on battery"),
    }
}

fn local(time: DateTime<Utc>) -> String {
    time.with_timezone(&Local)
        .format("%a, %d %b  ·  %H:%M")
        .to_string()
}

fn clock(d: Duration, round_up: bool) -> String {
    let seconds = d.as_secs() + u64::from(round_up && d.subsec_nanos() != 0);
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn shortcut(ctx: &Context, key: Key) -> bool {
    ctx.input(|i| {
        i.events.iter().any(|event| {
            matches!(event, egui::Event::Key {
                key: pressed, pressed: true, repeat: false, modifiers, ..
            } if *pressed == key && modifiers.matches_exact(Modifiers::CTRL))
        })
    })
}

impl Setup {
    fn limit(&self, now: Now) -> Result<Limit, String> {
        match self.schedule {
            Schedule::Timer => Limit::minutes(&self.minutes),
            Schedule::Until => session::next_time(&Local, now.wall, &self.until).map(Limit::Until),
            Schedule::Manual => Ok(Limit::Manual),
        }
    }

    fn plan(&self, now: Now, power: Power) -> Result<Plan, String> {
        self.guard.check(power)?;
        Ok(Plan {
            screen: self.screen,
            limit: self.limit(now)?,
            guard: self.guard,
            process: self.process.clone(),
        })
    }

    fn schedule(&mut self, ui: &mut Ui, t: Palette, now: Now) {
        ui::panel(ui, t, |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            ui.horizontal_wrapped(|ui| {
                ui.label(ui::section("Duration"));
                ui.add_space(ui::GAP);
                ui.selectable_value(&mut self.schedule, Schedule::Timer, "Timer");
                ui.selectable_value(&mut self.schedule, Schedule::Until, "Until time");
                ui.selectable_value(&mut self.schedule, Schedule::Manual, "No timer");
            });
            match self.schedule {
                Schedule::Timer => {
                    ui.horizontal_wrapped(|ui| {
                        for (n, text) in [
                            (15, "15m"),
                            (30, "30m"),
                            (60, "1h"),
                            (120, "2h"),
                            (240, "4h"),
                        ] {
                            ui.selectable_value(&mut self.minutes, n.to_string(), text);
                        }
                        ui.add_space(ui::GAP);
                        let field = ui.add(
                            TextEdit::singleline(&mut self.minutes)
                                .id_salt("minutes")
                                .desired_width(64.)
                                .horizontal_align(Align::Center)
                                .margin(egui::Margin::symmetric(6, 7)),
                        );
                        field.labelled_by(ui.label("minutes").id);
                    });
                }
                Schedule::Until => {
                    ui.horizontal_wrapped(|ui| {
                        let label = ui.label("Local time");
                        ui.add(
                            TextEdit::singleline(&mut self.until)
                                .id_salt("until")
                                .hint_text("HH:MM")
                                .desired_width(82.)
                                .horizontal_align(Align::Center)
                                .margin(egui::Margin::symmetric(6, 7)),
                        )
                        .labelled_by(label.id);
                        ui.label(ui::small(t, "24-hour clock  ·  next occurrence"));
                    });
                }
                Schedule::Manual => {}
            }
            match self.limit(now) {
                Ok(Limit::Timer(d)) => {
                    ui.label(ui::small(
                        t,
                        format!("Ends around {}  ·  1–1440 minutes", local(now.wall + d)),
                    ));
                }
                Ok(Limit::Until(at)) => {
                    ui.label(ui::small(
                        t,
                        format!(
                            "Ends {}  ·  in {}",
                            local(at),
                            clock((at - now.wall).to_std().unwrap_or_default(), true)
                        ),
                    ));
                }
                Ok(Limit::Manual) => {
                    ui.label(ui::small(
                        t,
                        "Runs until you stop, close Awake or reach a stop condition below.",
                    ));
                }
                Err(e) => {
                    ui.colored_label(t.danger, e);
                }
            }
        });
    }

    fn form(&mut self, ui: &mut Ui, t: Palette, now: Now, status: &Status) -> Option<Command> {
        let mut command = None;
        ui.horizontal(|ui| {
            ui::badge(ui, t, "No active request");
            if let Some(last) = status.history.front() {
                ui.add(
                    Label::new(ui::small(
                        t,
                        format!(
                            "Last session  ·  {}  ·  {}",
                            clock(last.elapsed, false),
                            last.reason
                        ),
                    ))
                    .truncate(),
                );
            } else {
                ui.label(ui::small(t, "Normal sleep settings apply until you start."));
            }
        });
        ui::panel(ui, t, |ui| {
            ui.columns(2, |columns| {
                for (col, screen, subtitle) in [
                    (0, false, "Let the screen turn off normally"),
                    (1, true, "Keep the display on too"),
                ] {
                    if ui::item(
                        &mut columns[col],
                        t,
                        mode(screen),
                        subtitle,
                        self.screen == screen,
                    )
                    .clicked()
                    {
                        self.screen = screen;
                    }
                }
            });
        });
        self.schedule(ui, t, now);
        ui::panel(ui, t, |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            ui.horizontal_wrapped(|ui| {
                ui.label(ui::section("Stop conditions"));
                ui.add_space(ui::GAP);
                egui::ComboBox::from_id_salt("battery")
                    .width(235.)
                    .selected_text(guard_text(self.guard))
                    .show_ui(ui, |ui| {
                        for guard in [
                            Guard::Off,
                            Guard::PluggedIn,
                            Guard::Reserve(10),
                            Guard::Reserve(20),
                            Guard::Reserve(30),
                            Guard::Reserve(50),
                        ] {
                            ui.selectable_value(&mut self.guard, guard, guard_text(guard));
                        }
                    });
            });
            if let Err(problem) = self.guard.check(status.power) {
                ui.colored_label(t.warning, problem);
            }
            ui.horizontal(|ui| {
                let label = if self.process.is_some() {
                    "Change app"
                } else {
                    "Choose app"
                };
                if ui.button(label).clicked() {
                    self.picker = Some(String::new());
                    command = Some(Command::ListApps);
                }
                if let Some(p) = &self.process {
                    let detail = format!("Stop when {} (PID {}) exits", p.name, p.pid);
                    if ui.button("Clear").clicked() {
                        self.process = None;
                    }
                    ui.add(Label::new(detail.clone()).truncate())
                        .on_hover_text(detail);
                } else {
                    ui.label(ui::small(t, "Optional: stop when a chosen process exits."));
                }
            });
        });
        ui.label(ui::small(t, "Minimize to keep running. Closing Awake releases its request; it never changes your power plan."));
        command
    }

    fn picker(&mut self, ctx: &Context, t: Palette, worker: &Worker) -> Option<Command> {
        let query = self.picker.as_mut()?;
        let mut command = None;
        let close = ui::dialog(ctx, t, "Stop when an app exits", |ui| {
            ui.label(ui::small(t, "Choose one running process in your Windows session. A background process may outlive its window."));
            let busy = worker.pending();
            let mut close = false;
            if busy || worker.status.apps.is_none() {
                ui.spinner();
            } else if let Some(apps) = &worker.status.apps {
                match apps {
                    Ok(apps) => {
                        ui::filter_bar(
                            ui,
                            t,
                            query,
                            "Find name or PID  ·  Ctrl+F",
                            &format!("{} total", apps.len()),
                        );
                        let mut filter = ui::TextFilter::new(query.trim());
                        let matches: Vec<_> = apps
                            .iter()
                            .filter(|p| {
                                filter.matches(&p.name) || filter.matches(&p.pid.to_string())
                            })
                            .collect();
                        if matches.is_empty() {
                            ui.label("No matches. Clear the filter or refresh.");
                        }
                        ScrollArea::vertical().max_height(230.).show_rows(
                            ui,
                            ui::ROW,
                            matches.len(),
                            |ui, range| {
                                for &p in &matches[range] {
                                    let pid = format!("PID {}", p.pid);
                                    let selected = self.process.as_ref() == Some(p);
                                    let row = ui.push_id((p.pid, p.created), |ui| {
                                        ui::row(
                                            ui,
                                            t,
                                            &[(&p.name, 0.7, Align::Min), (&pid, 0.3, Align::Max)],
                                            false,
                                            selected,
                                        )
                                    });
                                    if row.inner.on_hover_text(&p.name).clicked() {
                                        self.process = Some(p.clone());
                                        close = true;
                                    }
                                }
                            },
                        );
                    }
                    Err(e) => {
                        ui.colored_label(t.danger, e);
                    }
                }
            }
            ui.horizontal(|ui| {
                close |= ui.button("Cancel").clicked();
                if !busy
                    && (ui.button("Refresh  ·  F5").clicked()
                        || ui.input(|i| i.key_pressed(Key::F5)))
                {
                    command = Some(Command::ListApps);
                }
            });
            close
        });
        if close {
            self.picker = None;
        }
        command
    }
}

fn live(ui: &mut Ui, t: Palette, now: Now, s: &Session) -> Option<Command> {
    let mut command = None;
    let left = s.remaining(now);
    ui::panel(ui, t, |ui| {
        ui.horizontal(|ui| {
            ui::badge(ui, t, "Request active");
            ui.label(ui::section(mode(s.plan.screen)));
            if matches!(s.plan.limit, Limit::Timer(_))
                && ui
                    .add_enabled(s.can_extend(), egui::Button::new("+15 min"))
                    .on_hover_text("Extend timer  ·  Ctrl+E")
                    .clicked()
            {
                command = Some(Command::Control(Action::Extend));
            }
        });
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(clock(
                    left.unwrap_or_else(|| s.elapsed(now)),
                    left.is_some(),
                ))
                .font(ui::bold(52.))
                .color(t.accent),
            );
            match (s.plan.limit, left) {
                (Limit::Until(at), _) => {
                    ui.label(format!("Remaining  ·  scheduled for {}", local(at)));
                }
                (_, Some(d)) => {
                    ui.label(format!("Remaining  ·  ends around {}", local(now.wall + d)));
                }
                _ => {
                    ui.label("Elapsed  ·  no timer");
                }
            }
        });
        if let (Some(d), Some(total)) = (left, s.total()) {
            ui::meter(ui, t, 1. - d.as_secs_f32() / total.as_secs_f32(), t.accent);
        }
    });
    ui::panel(ui, t, |ui| {
        ui.spacing_mut().item_spacing.y = 6.;
        let mut screen = s.plan.screen;
        if ui.checkbox(&mut screen, "Keep the screen on too").changed() {
            command = Some(Command::Control(Action::Screen(screen)));
        }
        ui::property(ui, t, "Started", &local(s.started.wall));
        ui::property(ui, t, "Battery", &guard_text(s.plan.guard));
        if let Some(p) = &s.plan.process {
            ui::property(
                ui,
                t,
                "Also stop on exit",
                &format!("{}  ·  PID {}", p.name, p.pid),
            );
        }
    });
    ui.label(ui::small(t, "Minimize to keep running. Stop or exit to release. Manual sleep, locking and Windows policy can still take effect."));
    command
}

fn history(ui: &mut Ui, t: Palette, status: &Status) {
    ui.label(ui::small(
        t,
        "The last 20 completed sessions in this window. Nothing is saved to disk.",
    ));
    if status.history.is_empty() {
        ui::empty(
            ui,
            t,
            "\u{e81c}",
            "No sessions yet",
            "Completed sessions and the reason each one ended will appear here.",
        );
    }
    for record in &status.history {
        ui::panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui::badge(ui, t, &clock(record.elapsed, false));
                ui.label(ui::section(mode(record.screen)));
                ui.label(ui::small(t, local(record.started)));
            });
            ui.label(&record.reason);
            if let Some(name) = &record.process {
                ui.label(ui::small(t, format!("Watched {name}")));
            }
        });
    }
}

fn guide(ui: &mut Ui, t: Palette) {
    for (title, text) in [
        (
            "A temporary request",
            "Start asks Windows to prevent automatic idle sleep. PC only lets the screen go dark. PC + screen also requests the display. Minimizing is fine; closing always releases the request. Stop does not put the PC to sleep.",
        ),
        (
            "What still works",
            "You can still lock or sleep the PC. A screen saver, lid closure, power policy, critical battery or Modern Standby limits can override the request. Awake never simulates activity or changes a power plan.",
        ),
        (
            "Whichever happens first",
            "A timer, stop time, process exit or battery rule can end a session. Until time uses the next local occurrence, including tomorrow. Moving the clock back never extends a session. Battery protection also stops if Windows can’t verify the required power status.",
        ),
        (
            "Choosing an app",
            "Select a process by name and PID. Protected processes may be unavailable. Closing a window may leave a background process running; a restarted app needs to be selected again.",
        ),
    ] {
        ui::panel(ui, t, |ui| {
            ui.label(ui::section(title));
            ui.label(text);
        });
    }
    ui::panel(ui, t, |ui| {
        ui.label(ui::section("Keyboard"));
        for (keys, effect) in [
            ("Ctrl+Enter", "Start on the Session page"),
            ("Ctrl+.", "Stop from any page"),
            ("Ctrl+E", "Add 15 minutes to a timer"),
            ("Ctrl+F / F5", "Find or refresh the process list"),
            ("Ctrl+B", "Toggle the sidebar"),
        ] {
            ui::property(ui, t, keys, effect);
        }
    });
}

impl eframe::App for Awake {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e7e8}", "Session"),
                ("\u{e81c}", "Recent"),
                ("\u{e946}", "Guide"),
            ],
            "Ctrl+Enter   Start\nCtrl+.           Stop",
        );
        let t = self.shell.t;
        ctx.request_repaint_after(Duration::from_secs(5));
        if let Ok(worker) = &mut self.worker
            && let Err(e) = worker.update()
        {
            self.worker = Err(e);
        }
        let worker = match &mut self.worker {
            Ok(worker) => worker,
            Err(e) => {
                let mut retry = false;
                ui::body(t).show(ctx, |ui| {
                    ui.heading("Power monitor unavailable");
                    ui.colored_label(t.danger, e.as_str());
                    retry = ui::primary(ui, t, "Retry").clicked();
                });
                if retry {
                    self.worker = Worker::new(ctx);
                    self.setup.picker = None;
                }
                self.shell.finish(ctx);
                return;
            }
        };
        let status = &worker.status;
        let now = Now::read();
        let session = status.session.as_ref();
        let title = match session {
            Some(s) => {
                let timer = s
                    .remaining(now)
                    .map_or_else(|| "Active".to_string(), |d| clock(d, true));
                format!("{timer}  ·  {} — Rusty Awake", mode(s.plan.screen))
            }
            None => "Rusty Awake".to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        let enabled = !worker.pending() && self.setup.picker.is_none();
        let mut command = None;
        ui::body(t).show(ctx, |ui| {
            let heading = ["Stay awake", "Recent sessions", "Guide"][self.page];
            ui::header(ui, heading, |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    if let Some(s) = session {
                        if ui::primary(ui, t, "Stop now")
                            .on_hover_text("Ctrl+.")
                            .clicked()
                            || (enabled && shortcut(ctx, Key::Period))
                        {
                            command = Some(Command::Control(Action::Stop));
                        } else if enabled && s.can_extend() && shortcut(ctx, Key::E) {
                            command = Some(Command::Control(Action::Extend));
                        }
                        if self.page != 0 {
                            ui::badge(ui, t, "Active");
                        }
                    } else if self.page == 0 {
                        let plan = self.setup.plan(now, status.power);
                        let start = ui
                            .add_enabled_ui(plan.is_ok(), |ui| ui::primary(ui, t, "Start session"))
                            .inner;
                        if let Ok(plan) = plan {
                            if start.on_hover_text("Ctrl+Enter").clicked()
                                || (enabled && shortcut(ctx, Key::Enter))
                            {
                                command = Some(Command::Control(Action::Start(plan)));
                            }
                        } else if let Err(e) = plan {
                            start.on_disabled_hover_text(e);
                        }
                    }
                });
                if worker.pending() {
                    ui.spinner();
                }
                ui::badge(ui, t, &power_text(status.power));
            });
            ScrollArea::vertical()
                .id_salt((self.page, session.is_some()))
                .show(ui, |ui| {
                    if let Some(problem) = &status.problem {
                        ui.colored_label(t.danger, problem);
                    }
                    ui.add_enabled_ui(!worker.pending(), |ui| match self.page {
                        0 => {
                            let clicked = if let Some(s) = session {
                                live(ui, t, now, s)
                            } else {
                                self.setup.form(ui, t, now, status)
                            };
                            if command.is_none() {
                                command = clicked;
                            }
                        }
                        1 => history(ui, t, status),
                        _ => guide(ui, t),
                    });
                });
        });
        if self.setup.picker.is_some() && command.is_none() {
            command = self.setup.picker(ctx, t, worker);
        }
        if let Some(cmd) = command
            && let Err(e) = worker.submit(cmd)
        {
            self.shell.notice(e);
        }
        self.shell.finish(ctx);
    }
}
