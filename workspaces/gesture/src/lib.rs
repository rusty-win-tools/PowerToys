mod capture;
mod gesture;
mod listener;
mod pad;

use gesture::{
    Action, Binding, Button, MAX_SAMPLES, Modifier, Outcome, SHORTCUT_APPS, Settings, Trigger,
};
use listener::Listener;
use pad::Pad;
use pulse_ui::{self as p, Shell, eframe, egui::*};

const FILE: &str = "bindings.json";

pub fn open() {
    p::run("Gesture", |_, shell| Gesture::new(shell));
}

#[derive(Clone, Copy)]
enum Dialog {
    Delete(usize),
    Discard(Option<usize>),
    Arm,
    Recover,
}

struct Gesture {
    shell: Shell,
    page: usize,
    settings: Settings,
    load_error: Option<String>,
    listener: Option<Listener>,
    paused: bool,
    live: String,
    title: String,
    trigger: Trigger,
    threshold: u8,
    practice_app: String,
    pad: Pad,
    editing: Option<usize>,
    draft: Binding,
    filter: String,
    dialog: Option<Dialog>,
}

impl Gesture {
    fn new(shell: Shell) -> Self {
        let (settings, load_error) = match Settings::load(&shell.dir.join(FILE)) {
            Ok(s) => (s, None),
            Err(err) => (Settings::default(), Some(err.to_string())),
        };
        Self {
            shell,
            page: 0,
            trigger: settings.trigger,
            threshold: settings.threshold,
            settings,
            load_error,
            listener: None,
            paused: false,
            live: "Save a gesture, then start preview. Preview reserves the shown button chord but never sends keys.".into(),
            title: String::new(),
            practice_app: String::new(),
            pad: Pad::default(),
            editing: None,
            draft: Binding::default(),
            filter: String::new(),
            dialog: None,
        }
    }

    fn commit(&mut self, settings: Settings) -> bool {
        if let Err(e) = settings.save(&self.shell.dir.join(FILE)) {
            self.shell.notice(format!("Not saved: {e}"));
            return false;
        }
        if self.listener.is_some() {
            self.stop(true);
            self.live = "Changed settings. Resume preview when ready; shortcuts are off.".into();
        }
        self.settings = settings;
        true
    }

    fn start(&mut self, ctx: &Context, armed: bool) {
        self.listener = None;
        self.paused = false;
        match Listener::start(ctx, self.settings.clone(), armed) {
            Ok(listener) => {
                self.listener = Some(listener);
                self.live =
                    "Hold the modifier, draw with the selected button, release the button first."
                        .into();
            }
            Err(e) => self.live = format!("Listener unavailable: {e}"),
        }
        ctx.request_repaint();
    }

    fn stop(&mut self, pause: bool) {
        self.listener = None;
        self.paused = pause;
        self.live = "Mouse listener removed. Shortcuts are off; practice still works.".into();
    }

    fn status(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let t = self.shell.t;
        if let Some(listener) = &self.listener {
            if let Some(text) = listener.updates.take() {
                self.live = text;
            }
            if !listener.running() {
                self.stop(false);
                self.live = "Listener ended unexpectedly. Start preview to try again.".into();
            } else if self.dialog.is_none()
                && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::P))
            {
                self.stop(true);
            }
        }
        let state = match self.listener.as_ref().map(|l| l.armed) {
            Some(true) => "Shortcuts on",
            Some(false) => "Preview on",
            None if self.paused => "Paused",
            None => "Stopped",
        };
        let trigger = self.settings.trigger.label();
        let title = format!("Rusty Gesture  ·  {state}  ·  {trigger}");
        if self.title != title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        ui.horizontal_wrapped(|ui| {
            if self.listener.as_ref().is_some_and(|l| l.armed) {
                ui.label(RichText::new(state).font(p::bold(p::BODY)).color(t.warning));
            } else {
                p::badge(ui, t, state);
            }
            ui.label(trigger);
            if self.listener.is_some() {
                if ui.button("Pause  ·  Ctrl+P").clicked() {
                    self.stop(true);
                }
            } else {
                let enabled = self.settings.bindings.iter().any(|b| b.enabled);
                let title = if self.paused {
                    "Resume preview"
                } else {
                    "Start preview"
                };
                if ui
                    .add_enabled(enabled, p::egui::Button::new(title))
                    .on_hover_text("Reserves only the chosen button chord outside Gesture. Shows matches without sending keys.")
                    .on_disabled_hover_text("Save and enable at least one gesture first.")
                    .clicked()
                {
                    self.start(&ctx, false);
                }
            }
            if (self.listener.is_some() || self.paused) && ui.button("Stop").clicked() {
                self.stop(false);
            }
            if self.page != 2 && ui.link("Activation settings").clicked() {
                self.page = 2;
            }
        });
        ui.add(Label::new(p::small(t, &self.live)).truncate())
            .on_hover_text(&self.live);
        ui.separator();
    }

    fn open(&mut self, index: Option<usize>) {
        self.editing = index;
        self.draft = index
            .map(|i| self.settings.bindings[i].clone())
            .unwrap_or_default();
        self.practice_app.clone_from(&self.draft.app);
        self.pad = Pad::default();
        self.page = 0;
    }

    fn request_open(&mut self, index: Option<usize>) {
        if index.is_some() && self.editing == index {
            self.page = 0;
        } else if self.draft
            != self
                .editing
                .map(|i| self.settings.bindings[i].clone())
                .unwrap_or_default()
        {
            self.dialog = Some(Dialog::Discard(index));
        } else {
            self.open(index);
        }
    }

    fn save_draft(&mut self) {
        let mut settings = self.settings.clone();
        let i = self.editing.unwrap_or(settings.bindings.len());
        let mut binding = self.draft.clone();
        binding.name = binding.name.trim().to_string();
        binding.app = binding.app.trim().to_lowercase();
        if self.editing.is_some() {
            settings.bindings[i] = binding.clone();
        } else {
            settings.bindings.push(binding.clone());
        }
        if self.commit(settings) {
            self.editing = Some(i);
            self.practice_app.clone_from(&binding.app);
            self.draft = binding;
            self.shell.notice("Gesture saved. Draw again to test it.");
        }
    }

    fn practice(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Practice & train", |ui| {
            if ui.button("New gesture").clicked() {
                self.request_open(None);
            }
        });
        p::card_row(ui, t, 2, |columns| {
            columns[0].scope(|ui| {
                ui.horizontal(|ui| {
                    ui.label(p::section("Practice pad"));
                    if ui.small_button("Clear").clicked() {
                        self.pad = Pad::default();
                    }
                });
                self.pad.show(ui, t);
                ui.label(p::small(
                    t,
                    "Ring = start. Dot = end. Practice never sends keys.",
                ));
                let can_add = matches!(self.pad.result, Some(Ok(_)))
                    && self.draft.samples.len() < MAX_SAMPLES;
                if ui
                    .add_enabled_ui(can_add, |ui| p::primary(ui, t, "Add stroke to draft"))
                    .inner
                    .clicked()
                    && let Some(Ok(shape)) = self.pad.result.take()
                {
                    self.draft.samples.push(shape);
                    self.pad = Pad::default();
                }
                ui.separator();
                ui.label(p::section("Test saved gestures"));
                let mut apps: Vec<_> = self
                    .settings
                    .bindings
                    .iter()
                    .filter(|b| !b.app.is_empty())
                    .map(|b| b.app.as_str())
                    .collect();
                apps.sort_unstable();
                apps.dedup();
                ComboBox::from_id_salt("practice-app")
                    .selected_text(if self.practice_app.is_empty() {
                        "Other app"
                    } else {
                        &self.practice_app
                    })
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.practice_app, String::new(), "Other app");
                        for app in apps {
                            ui.selectable_value(&mut self.practice_app, app.to_string(), app);
                        }
                    });
                match &self.pad.result {
                    Some(Ok(shape)) => {
                        let outcome = self.settings.recognize(shape, &self.practice_app);
                        let color = if matches!(outcome, Outcome::Match(..)) {
                            t.accent
                        } else {
                            t.warning
                        };
                        p::meter(ui, t, f32::from(outcome.score()) / 100., color);
                        ui.colored_label(color, outcome.describe(&self.settings));
                        if let Outcome::Match(i, _) = outcome {
                            let b = &self.settings.bindings[i];
                            ui.label(p::small(
                                t,
                                format!("{}  ·  {}", b.scope(), b.action.label()),
                            ));
                        }
                    }
                    Some(Err(message)) => {
                        ui.colored_label(t.warning, *message);
                    }
                    None => {
                        ui.label(p::small(
                            t,
                            format!("Draw to compare  ·  {}% required", self.settings.threshold),
                        ));
                    }
                }
            });
            columns[1].scope(|ui| self.editor(ui));
        });
    }

    fn editor(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let editing = self.editing.is_some();
        ui.label(p::section(if editing {
            "Edit gesture"
        } else {
            "New gesture"
        }));
        ui.add(
            TextEdit::singleline(&mut self.draft.name)
                .hint_text("Gesture name")
                .char_limit(48)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal(|ui| {
            ui.label("Foreground app");
            ui.menu_button("Choose", |ui| {
                for app in std::iter::once("").chain(SHORTCUT_APPS.iter().copied()) {
                    if ui
                        .button(if app.is_empty() { "All apps" } else { app })
                        .clicked()
                    {
                        self.draft.app = app.into();
                        ui.close();
                    }
                }
            });
        });
        ui.add(
            TextEdit::singleline(&mut self.draft.app)
                .hint_text("Blank for all, or an app.exe")
                .char_limit(128)
                .desired_width(f32::INFINITY),
        );
        let allowed = gesture::supports_shortcuts(&self.draft.app);
        if !allowed {
            self.draft.action = Action::Preview;
        }
        ui.add_enabled_ui(allowed, |ui| {
            ComboBox::from_id_salt("action")
                .width(ui.available_width())
                .selected_text(self.draft.action.label())
                .show_ui(ui, |ui| {
                    for action in Action::ALL {
                        ui.selectable_value(&mut self.draft.action, action, action.label());
                    }
                });
        });
        ui.label(p::small(
            t,
            if allowed {
                "Sending requires a separate opt-in under Activation."
            } else {
                "Only apps in Choose support sending shortcuts."
            },
        ));
        ui.label(format!(
            "Examples  ·  {} / {MAX_SAMPLES}",
            self.draft.samples.len()
        ));
        if self.draft.samples.is_empty() {
            ui.label(p::small(
                t,
                "Draw on the pad, then add the stroke. Add variations to train the same gesture.",
            ));
        } else {
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                for (i, shape) in self.draft.samples.iter().enumerate() {
                    if pad::thumbnail(ui, t, shape, 42., true) {
                        remove = Some(i);
                    }
                }
            });
            if let Some(i) = remove {
                self.draft.samples.remove(i);
            }
            ui.label(p::small(t, "Select a thumbnail to remove that example."));
        }
        ui.checkbox(&mut self.draft.enabled, "Enabled");
        for warning in self.settings.warnings(&self.draft, self.editing) {
            ui.colored_label(t.warning, format!("Overlap: {warning}"));
        }
        let valid = self.draft.validate();
        if let Err(message) = valid
            && !self.draft.samples.is_empty()
        {
            ui.label(p::small(t, message));
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled_ui(valid.is_ok(), |ui| p::primary(ui, t, "Save gesture"))
                .inner
                .clicked()
            {
                self.save_draft();
            }
            if editing && ui.button("Revert").clicked() {
                self.open(self.editing);
            }
        });
    }

    fn library(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Gestures", |ui| {
            if p::primary(ui, t, "New gesture").clicked() {
                self.request_open(None);
            }
        });
        if self.settings.bindings.is_empty() {
            p::empty(
                ui,
                t,
                "\u{e70f}",
                "No gestures yet",
                "Draw a shape on the practice pad, add an example and give it a name.",
            );
            return;
        }
        p::filter_bar(
            ui,
            t,
            &mut self.filter,
            "Search names, apps or actions",
            &format!("{} saved", self.settings.bindings.len()),
        );
        let mut action = None;
        let mut found = false;
        let mut filter = p::TextFilter::new(self.filter.trim());
        for (i, binding) in self.settings.bindings.iter().enumerate() {
            if !(filter.matches(&binding.name)
                || filter.matches(binding.scope())
                || filter.matches(binding.action.label()))
            {
                continue;
            }
            found = true;
            p::panel(ui, t, |ui| {
                ui.horizontal(|ui| {
                    pad::thumbnail(ui, t, &binding.samples[0], 58., false);
                    ui.allocate_ui_with_layout(
                        vec2((ui.available_width() - 220.).max(150.), 64.),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.add(Label::new(p::section(&binding.name)).truncate())
                                .on_hover_text(&binding.name);
                            let detail = format!(
                                "{}  ·  {}  ·  {} example(s)",
                                binding.scope(),
                                binding.action.label(),
                                binding.samples.len()
                            );
                            ui.add(Label::new(p::small(t, &detail)).truncate())
                                .on_hover_text(detail);
                        },
                    );
                    ui.label(if binding.enabled {
                        "Enabled"
                    } else {
                        "Disabled"
                    });
                    if ui.button("Edit").clicked() {
                        action = Some((i, false));
                    }
                    if ui.button("Delete").clicked() {
                        action = Some((i, true));
                    }
                });
            });
        }
        if !found {
            ui.label("No gestures match this search.");
        }
        if let Some((index, delete)) = action {
            if delete {
                self.dialog = Some(Dialog::Delete(index));
            } else {
                self.request_open(Some(index));
            }
        }
    }

    fn activation(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Activation", |_| {});
        p::panel(ui, t, |ui| {
            ui.label(p::section("Hold to draw outside Gesture"));
            ui.label("Press the modifier first. Hold it while you draw, then release the mouse button first. Release the modifier early to cancel.");
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.trigger.modifier, Modifier::Control, "Ctrl");
                ui.selectable_value(&mut self.trigger.modifier, Modifier::Shift, "Shift");
                ui.selectable_value(&mut self.trigger.modifier, Modifier::Both, "Ctrl + Shift");
                ui.separator();
                ui.selectable_value(&mut self.trigger.button, Button::Middle, "Middle button");
                ui.selectable_value(&mut self.trigger.button, Button::Right, "Right button");
            });
            ui.add(
                Slider::new(&mut self.threshold, 75..=96)
                    .text("Minimum similarity")
                    .suffix("%"),
            );
            ui.label(p::small(t, "Higher values require a closer match. Ties within six points won’t run; an app match takes priority over an all-apps match in that band."));
            let changed =
                self.trigger != self.settings.trigger || self.threshold != self.settings.threshold;
            if ui
                .add_enabled_ui(changed, |ui| p::primary(ui, t, "Save activation"))
                .inner
                .clicked()
            {
                let mut settings = self.settings.clone();
                settings.trigger = self.trigger;
                settings.threshold = self.threshold;
                if self.commit(settings) {
                    self.shell.notice("Activation saved.");
                }
            }
        });
        p::panel(ui, t, |ui| {
            ui.label(p::section("Shortcuts for this session"));
            ui.label("Preview only shows the latest match. To send keys, save a named shortcut for a supported app, test it in preview, then opt in below.");
            ui.label(p::small(t, SHORTCUT_APPS.join("  ·  ")));
            if self.listener.as_ref().is_some_and(|l| l.armed) {
                if ui.button("Switch to preview").clicked() {
                    self.start(ui.ctx(), false);
                }
            } else {
                let can_arm = self
                    .settings
                    .bindings
                    .iter()
                    .any(|b| b.enabled && b.action != Action::Preview);
                if ui
                    .add_enabled(can_arm, p::egui::Button::new("Start with shortcuts…"))
                    .clicked()
                {
                    self.dialog = Some(Dialog::Arm);
                }
            }
        });
        ui.label(p::small(t, "Only the chosen button chord is consumed. The hook stays active when minimized. Pause, Stop, saving changes or closing Gesture removes it. Only saved shapes and settings go to disk."));
    }

    fn confirm(&mut self, ctx: &Context, dialog: Dialog) {
        let t = self.shell.t;
        let (title, message, button) = match dialog {
            Dialog::Delete(i) => (
                "Delete gesture?",
                format!(
                    "Remove “{}” and its saved examples? This cannot be undone.",
                    self.settings.bindings[i].name
                ),
                "Delete",
            ),
            Dialog::Discard(_) => (
                "Discard draft?",
                "Unsaved examples and changes will be lost.".into(),
                "Discard",
            ),
            Dialog::Arm => (
                "Allow named shortcuts?",
                format!(
                    "Using {} will consume that button press and may send Find or Zoom shortcuts to the foreground app, even when minimized. Check the key bindings in your apps first. Release modifiers promptly after the button. Pause or Stop turns sending off.",
                    self.settings.trigger.label()
                ),
                "Enable for now",
            ),
            Dialog::Recover => (
                "Back up unreadable settings?",
                "Move the original file aside in the same folder and start with an empty library."
                    .into(),
                "Back up and reset",
            ),
        };
        let mut confirm = false;
        if p::dialog(ctx, t, title, |ui| {
            ui.label(message);
            if matches!(dialog, Dialog::Arm) {
                ScrollArea::vertical().max_height(140.).show(ui, |ui| {
                    for b in self
                        .settings
                        .bindings
                        .iter()
                        .filter(|b| b.enabled && b.action != Action::Preview)
                    {
                        ui.label(p::small(
                            t,
                            format!("{}  ·  {}  ·  {}", b.name, b.app, b.action.label()),
                        ));
                    }
                });
            }
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancel").clicked();
                confirm = p::primary(ui, t, button).clicked();
                cancel || confirm
            })
            .inner
        }) {
            self.dialog = None;
        }
        if confirm {
            match dialog {
                Dialog::Arm => self.start(ctx, true),
                Dialog::Discard(index) => self.open(index),
                Dialog::Delete(i) => {
                    let mut settings = self.settings.clone();
                    settings.bindings.remove(i);
                    if self.commit(settings) {
                        if self.editing == Some(i) {
                            self.open(None);
                            self.page = 1;
                        } else if let Some(index) = &mut self.editing
                            && *index > i
                        {
                            *index -= 1;
                        }
                        self.shell.notice("Gesture deleted.");
                    }
                }
                Dialog::Recover => {
                    let time = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default();
                    let path = self.shell.dir.join(FILE);
                    let backup = path.with_extension(format!("backup-{}.json", time.as_millis()));
                    match std::fs::rename(&path, &backup) {
                        Ok(()) => {
                            self.load_error = None;
                            self.shell.notice(format!("Backup: {}", backup.display()));
                        }
                        Err(e) => self
                            .shell
                            .notice(format!("Could not back up settings: {e}")),
                    }
                }
            }
        }
    }
}

impl eframe::App for Gesture {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e70f}", "Practice"),
                ("\u{e8fd}", "Gestures"),
                ("\u{e713}", "Activation"),
            ],
            "Ctrl+P   Pause here\nCtrl+F   Search library",
        );
        p::body(self.shell.t).show(ctx, |ui| {
            if let Some(error) = &self.load_error {
                ui.heading("Settings could not be loaded");
                ui.label(error);
                ui.label(format!(
                    "Your file has not been changed: {}",
                    self.shell.dir.join(FILE).display()
                ));
                if ui.button("Back up and reset…").clicked() {
                    self.dialog = Some(Dialog::Recover);
                }
                return;
            }
            self.status(ui);
            ScrollArea::vertical()
                .id_salt(("page", self.page))
                .auto_shrink([false, false])
                .show(ui, |ui| match self.page {
                    0 => self.practice(ui),
                    1 => self.library(ui),
                    _ => self.activation(ui),
                });
        });
        if let Some(dialog) = self.dialog {
            self.confirm(ctx, dialog);
        }
        self.shell.finish(ctx);
    }
}
