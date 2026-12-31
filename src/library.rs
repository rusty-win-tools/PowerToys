use crate::catalog::{GROUPS, TOOLS, Tool};
use anyhow::{Result, ensure};
use pulse_ui::{
    self as p, Shell,
    egui::*,
    native::{self, Hotkey},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::PathBuf,
    process::{Child, Command},
    time::Duration,
};

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct Preferences {
    favorites: Vec<Tool>,
    recent: Vec<Tool>,
    shortcuts: BTreeMap<char, Tool>,
    remember: bool,
    sets: BTreeMap<String, Vec<Tool>>,
}

fn validate_set(name: &str, tools: &[Tool]) -> Result<()> {
    ensure!(
        !name.trim().is_empty() && name.chars().count() <= 48,
        "Enter a name up to 48 characters."
    );
    ensure!(
        (1..=6).contains(&tools.len()),
        "Choose one to six workspace windows."
    );
    for (i, tool) in tools.iter().enumerate() {
        ensure!(
            tool.entry().workspace.is_some() && !tools[..i].contains(tool),
            "Use distinct workspace tools only."
        );
    }
    Ok(())
}

impl Preferences {
    fn used(&mut self, tool: Tool) {
        if self.remember {
            self.recent.retain(|x| *x != tool);
            self.recent.insert(0, tool);
            self.recent.truncate(12);
        }
    }

    fn assign(&mut self, tool: Tool, key: Option<char>) -> Result<()> {
        if let Some(k) = key {
            ensure!(
                k.is_ascii_uppercase() || k.is_ascii_digit(),
                "Choose A-Z or 0-9."
            );
            if let Some(other) = self.shortcuts.get(&k) {
                ensure!(*other == tool, "Already used by {}.", other.entry().name);
            }
        }
        self.shortcuts.retain(|_, t| *t != tool);
        if let Some(k) = key {
            self.shortcuts.insert(k, tool);
        }
        Ok(())
    }
}

pub struct Library {
    prefs: Preferences,
    path: PathBuf,
    error: Option<String>,
    hotkeys: HashMap<Tool, Result<Hotkey, String>>,
    hwnd: isize,
    running: Vec<(Tool, Child)>,
    query: String,
    group: usize,
    focus: bool,
    files: Vec<PathBuf>,
    notice: Option<String>,
    set_name: String,
    selected: Vec<Tool>,
    failed: Vec<String>,
}

#[derive(Clone, Copy)]
pub enum Action {
    Open(Tool),
    Files(Tool),
    Favorite(Tool),
    Key(Tool, Option<char>),
    History(bool),
}

pub fn file_count(count: usize) -> String {
    match count {
        1 => "1 file".into(),
        _ => format!("{count} files"),
    }
}

impl Library {
    pub fn new(cc: &p::eframe::CreationContext<'_>, shell: &Shell) -> Self {
        let path = shell.dir.join("library.json");
        let data = match fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Preferences {
                remember: true,
                ..Default::default()
            }),
            Err(e) => Err(e.to_string()),
        };
        let mut lib = Self {
            error: data.as_ref().err().cloned(),
            prefs: data.unwrap_or_default(),
            path,
            hwnd: native::window(cc),
            hotkeys: HashMap::new(),
            running: vec![],
            query: String::new(),
            group: 0,
            focus: true,
            files: vec![],
            notice: None,
            set_name: String::new(),
            selected: vec![],
            failed: vec![],
        };
        lib.add(std::env::args_os().skip(1).map(PathBuf::from));
        for (&key, &tool) in &lib.prefs.shortcuts {
            if key.is_ascii_uppercase() || key.is_ascii_digit() {
                lib.hotkeys.insert(
                    tool,
                    lib.register(&cc.egui_ctx, key).map_err(|e| e.to_string()),
                );
            }
        }
        lib
    }

    fn register(&self, ctx: &Context, key: char) -> Result<Hotkey> {
        Ok(Hotkey::register(
            ctx,
            self.hwnd,
            native::MOD_CONTROL | native::MOD_ALT | native::MOD_SHIFT,
            key as u32,
        )?)
    }

    fn save(&mut self, prefs: Preferences) -> Result<()> {
        ensure!(
            self.error.is_none(),
            "Repair library.json before saving preferences."
        );
        p::save(&self.path, serde_json::to_vec_pretty(&prefs)?)?;
        self.prefs = prefs;
        Ok(())
    }

    pub fn act(&mut self, ctx: &Context, action: Action) -> Result<Option<Tool>> {
        let mut prefs = self.prefs.clone();
        match action {
            Action::Open(tool) | Action::Files(tool) => {
                let send = matches!(action, Action::Files(_));
                if send {
                    ensure!(
                        tool.accepts(&self.files),
                        "Choose files compatible with {}.",
                        tool.entry().name
                    );
                    ensure!(
                        self.files.iter().all(|f| f.is_file()),
                        "A file has moved. Remove missing files from the tray and try again."
                    );
                }
                if tool.entry().workspace.is_some() {
                    let active = self.running.iter().find(|(t, _)| *t == tool);
                    if let Some((_, child)) = active {
                        ensure!(
                            !send,
                            "Close {} first, or drop the files in its open window.",
                            tool.entry().name
                        );
                        let win = crate::native::windows()
                            .map_err(anyhow::Error::msg)?
                            .into_iter()
                            .find(|w| w.id.process == child.id());
                        if let Some(w) = win {
                            native::activate(w.id.handle);
                        } else {
                            anyhow::bail!(
                                "{} is already running. Check your taskbar.",
                                tool.entry().name
                            );
                        }
                    } else {
                        let mut cmd = Command::new(std::env::current_exe()?);
                        cmd.arg("--workspace").arg(format!("{tool:?}"));
                        if send {
                            cmd.args(&self.files);
                        }
                        self.running.push((tool, cmd.spawn()?));
                    }
                }
                prefs.used(tool);
                if self.error.is_none()
                    && prefs.recent != self.prefs.recent
                    && let Err(e) = self.save(prefs)
                {
                    self.notice = Some(format!("Couldn't update the recent list: {e}"));
                }
                return Ok(tool.entry().workspace.is_none().then_some(tool));
            }
            Action::Favorite(tool) => {
                if prefs.favorites.contains(&tool) {
                    prefs.favorites.retain(|x| *x != tool);
                } else {
                    prefs.favorites.push(tool);
                }
            }
            Action::History(enabled) => {
                prefs.remember = enabled;
                prefs.recent.clear();
            }
            Action::Key(tool, key) => {
                prefs.assign(tool, key)?;
                let new = key.map(|k| self.register(ctx, k)).transpose()?;
                self.save(prefs)?;
                self.hotkeys.remove(&tool);
                if let Some(h) = new {
                    self.hotkeys.insert(tool, Ok(h));
                }
                return Ok(None);
            }
        }
        self.save(prefs)?;
        Ok(None)
    }

    pub fn poll(&mut self, ctx: &Context) -> Option<(Tool, isize)> {
        self.running
            .retain_mut(|(_, c)| matches!(c.try_wait(), Ok(None)));
        if !self.running.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        self.hotkeys
            .iter()
            .find_map(|(tool, key)| key.as_ref().ok()?.take().map(|hwnd| (*tool, hwnd)))
    }

    pub fn reset(&mut self) {
        self.focus = true;
        self.query.clear();
        self.group = 0;
    }

    pub fn favorite(&self, tool: Tool) -> &'static str {
        if self.prefs.favorites.contains(&tool) {
            "Unpin"
        } else {
            "Pin"
        }
    }

    pub fn selection(&self) -> &[PathBuf] {
        &self.files
    }

    pub fn add(&mut self, files: impl IntoIterator<Item = PathBuf>) {
        let mut skipped = 0;
        for file in files {
            if self.files.contains(&file) {
                continue;
            }
            if self.files.len() >= 128 || !file.is_file() {
                skipped += 1;
            } else {
                self.files.push(file);
            }
        }
        if skipped > 0 {
            self.notice = Some(format!(
                "Skipped {skipped}. Choose up to 128 regular files."
            ));
        }
    }

    pub fn sets(&mut self, ui: &mut Ui, shell: &mut Shell) {
        let t = shell.t;
        ui.label(p::small(t,"Choose up to six separate workspaces. Review the list before opening them. A set never runs automatically."));
        ui.horizontal_wrapped(|ui| {
            for (name, selection) in [
                (
                    "Review a screenshot",
                    vec![Tool::Canvas, Tool::Lens, Tool::Spec],
                ),
                (
                    "Organize photos",
                    vec![Tool::Peek, Tool::Batch, Tool::Images],
                ),
                (
                    "Prepare a demo",
                    vec![Tool::Awake, Tool::Pointer, Tool::Mosaic],
                ),
            ] {
                if ui.button(name).clicked() {
                    self.set_name = name.into();
                    self.selected = selection;
                    self.failed.clear();
                }
            }
        });
        p::panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut self.set_name)
                        .char_limit(48)
                        .hint_text("Name this set")
                        .desired_width(190.),
                );
                let name = self.set_name.trim().to_string();
                let exists = self.prefs.sets.contains_key(&name);
                let mut save = None;
                if ui
                    .add_enabled(
                        exists || self.prefs.sets.len() < 24,
                        Button::new(if exists { "Replace set" } else { "Save set" }),
                    )
                    .clicked()
                {
                    match validate_set(&name, &self.selected) {
                        Err(e) => shell.notice(e.to_string()),
                        Ok(()) => {
                            let mut prefs = self.prefs.clone();
                            prefs.sets.insert(name, self.selected.clone());
                            save = Some(prefs);
                        }
                    }
                }
                ui.menu_button(format!("Saved ({})", self.prefs.sets.len()), |ui| {
                    ScrollArea::vertical().max_height(250.).show(ui, |ui| {
                        for (name, tools) in &self.prefs.sets {
                            ui.horizontal(|ui| {
                                if ui.button(name).clicked() {
                                    self.selected = tools.clone();
                                    self.set_name = name.clone();
                                    self.failed.clear();
                                    ui.close();
                                }
                                ui.menu_button("Delete", |ui| {
                                    if ui.button("Confirm delete").clicked() {
                                        let mut prefs = self.prefs.clone();
                                        prefs.sets.remove(name);
                                        save = Some(prefs);
                                        ui.close();
                                    }
                                });
                            });
                        }
                    });
                });
                if ui.button("Clear selection").clicked() {
                    self.selected.clear();
                    self.set_name.clear();
                    self.failed.clear();
                }
                if let Some(prefs) = save {
                    match self.save(prefs) {
                        Ok(()) => shell.notice("Saved sets updated."),
                        Err(e) => shell.notice(e.to_string()),
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                for e in TOOLS.iter().filter(|e| e.workspace.is_some()) {
                    let active = self.selected.contains(&e.tool);
                    if ui
                        .add_enabled(
                            active || self.selected.len() < 6,
                            Button::selectable(active, e.name),
                        )
                        .on_hover_text(e.detail)
                        .clicked()
                    {
                        if active {
                            self.selected.retain(|t| *t != e.tool);
                        } else {
                            self.selected.push(e.tool);
                        }
                        self.failed.clear();
                    }
                }
            });
        });
        if !self.selected.is_empty() {
            ui.label(
                self.selected
                    .iter()
                    .map(|t| t.entry().name)
                    .collect::<Vec<_>>()
                    .join("  +  "),
            );
            if p::primary(ui, t, "Open selected windows").clicked() {
                self.failed.clear();
                if let Err(e) = validate_set("Session", &self.selected) {
                    self.failed.push(e.to_string());
                } else {
                    for tool in self.selected.clone() {
                        if let Err(e) = self.act(ui.ctx(), Action::Open(tool)) {
                            self.failed.push(format!("{}: {e:#}", tool.entry().name));
                        }
                    }
                }
            }
        }
        for msg in &self.failed {
            ui.colored_label(t.warning, msg);
        }
    }

    pub fn home(&mut self, ui: &mut Ui, shell: &mut Shell, tab: usize) -> Option<Action> {
        let t = shell.t;
        let mut action = None;
        if let Some(notice) = self.notice.take() {
            shell.notice(notice);
        }
        p::header(
            ui,
            [
                "All utilities",
                "Pinned",
                "Recent",
                "File tray",
                "Shortcuts",
                "Preferences",
            ][tab],
            |ui| {
                if !self.running.is_empty() {
                    p::badge(ui, t, &format!("{} open", self.running.len()));
                }
                if tab == 0 {
                    ui.label(p::small(t, format!("{} built in", TOOLS.len())));
                }
            },
        );
        if let Some(msg) = &self.error {
            ui.colored_label(
                t.danger,
                format!("Cannot read library.json: {msg}. Preferences are read-only."),
            );
        }
        if tab == 3 {
            p::panel(ui, t, |ui| {
                ui.label(p::section("Work on the same selection"));
                ui.label(p::small(t,"Drop up to 128 files. Send the selection for review; the tray never modifies your files."));
                ui.horizontal_wrapped(|ui| {
                    if p::primary(ui, t, "Choose files").clicked()
                        && let Some(paths) = rfd::FileDialog::new().pick_files()
                    {
                        self.add(paths);
                    }
                    ui.label(file_count(self.files.len()));
                    if ui.button("Clear").clicked() {
                        self.files.clear();
                    }
                });
            });
            let mut remove = None;
            ScrollArea::vertical().id_salt("tray").show(ui, |ui| {
                if !self.files.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for entry in TOOLS {
                            let Some(hint) = entry.tool.file_hint() else {
                                continue;
                            };
                            let running = self.running.iter().any(|(tool, _)| *tool == entry.tool);
                            if ui
                                .add_enabled(
                                    !running && entry.tool.accepts(&self.files),
                                    Button::new(entry.name),
                                )
                                .on_hover_text(hint)
                                .on_disabled_hover_text(if running {
                                    "Drop files in the open workspace or close it before sending."
                                } else {
                                    hint
                                })
                                .clicked()
                            {
                                action = Some(Action::Files(entry.tool));
                            }
                        }
                    });
                    ui.separator();
                }
                for (i, path) in self.files.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if p::glyph_button(ui, "\u{e711}", "Remove from tray").clicked() {
                            remove = Some(i);
                        }
                        ui.add(Label::new(path.display().to_string()).truncate())
                            .on_hover_text(path.display().to_string());
                    });
                }
            });
            if let Some(i) = remove {
                self.files.remove(i);
            }
            return action;
        }
        if tab == 5 {
            ScrollArea::vertical().id_salt("prefs").show(ui,|ui|{
            p::panel(ui, t, |ui| {
                ui.label(p::section("Local preferences"));
                let mut enabled = self.prefs.remember;
                if ui
                    .checkbox(&mut enabled, "Remember my last 12 tools")
                    .changed()
                    || ui.button("Clear recent tools").clicked()
                {
                    action = Some(Action::History(enabled));
                }
                ui.label(p::small(t,"Only tool names are recorded here. File tray entries are never saved. Each workspace keeps its own preferences and history."));
                if ui.button("Show settings folder").clicked()
                    && let Err(e) = native::reveal(&shell.dir)
                {
                    shell.notice(e.to_string());
                }
            });
            p::panel(ui, t, |ui| {
                ui.label(p::section("Using Power Toys"));
                for (key, hint) in [
                    ("Ctrl+K", "Search all utilities"),
                    (
                        "Ctrl+1 to 4",
                        "Window board, pixel mixer, text bench and ruler",
                    ),
                    ("Ctrl+B", "Toggle the navigation rail"),
                    ("Enter", "Open the first search result"),
                ] {
                    p::property(ui, t, key, hint);
                }
                ui.label(p::small(t,"Tools marked with an arrow open in their own window. Closing the dashboard leaves these windows open."));
            });
            });
            return action;
        }
        let search = p::search(
            ui,
            &mut self.query,
            "Find a tool or task   Ctrl+K",
            ui.available_width() - 25.,
        );
        if self.focus {
            search.request_focus();
            self.focus = false;
        }
        let enter = search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if tab == 0 {
            ui.horizontal_wrapped(|ui| {
                for (i, name) in GROUPS.iter().enumerate() {
                    ui.selectable_value(&mut self.group, i, *name);
                }
            });
        } else if tab == 4 {
            ui.label(p::small(t,"Ctrl+Alt+Shift + a letter or number while the dashboard is open. A window board shortcut toggles the active window's pin."));
        }
        let mut entries = TOOLS
            .iter()
            .filter(|e| {
                e.matches(&self.query)
                    && match tab {
                        0 => self.group == 0 || e.group == self.group,
                        1 => self.prefs.favorites.contains(&e.tool),
                        2 => self.prefs.recent.contains(&e.tool),
                        _ => true,
                    }
            })
            .collect::<Vec<_>>();
        if tab == 2 {
            entries.sort_by_key(|e| self.prefs.recent.iter().position(|t| *t == e.tool));
        }
        if entries.is_empty() {
            p::empty(
                ui,
                t,
                "\u{e721}",
                "No utilities here",
                match tab {
                    1 => "Choose Pin on a utility in All utilities.",
                    2 => "Open a tool or enable history in Preferences.",
                    _ => "Try a shorter search or change categories.",
                },
            );
        } else if enter && tab != 4 {
            action = Some(Action::Open(entries[0].tool));
        }
        let cols = if tab == 4 {
            1
        } else if ui.available_width() > 1100. {
            3
        } else {
            2
        };
        let mut list = ScrollArea::vertical()
            .id_salt(("utilities", tab, self.group))
            .auto_shrink([false, false]);
        if search.changed() {
            list = list.vertical_scroll_offset(0.);
        }
        list.show(ui, |ui| {
            for row in entries.chunks(cols) {
                p::card_row(ui, t, cols, |columns| {
                    for (ui, e) in columns.iter_mut().zip(row) {
                        let tool = e.tool;
                        let key = self
                            .prefs
                            .shortcuts
                            .iter()
                            .find(|(_, v)| **v == tool)
                            .map(|(k, _)| *k);
                        ui.scope(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(e.icon)
                                        .font(p::symbol(22.))
                                        .color(t.series[e.group - 1]),
                                );
                                ui.add(Label::new(p::section(e.name)).truncate())
                                    .on_hover_text(e.name);
                                if tab == 4 {
                                    let mut chosen = key;
                                    ComboBox::from_id_salt(tool)
                                        .width(90.)
                                        .selected_text(key.map_or("Off".into(), |v| v.to_string()))
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(&mut chosen, None, "Off");
                                            for k in ('A'..='Z').chain('0'..='9') {
                                                ui.selectable_value(
                                                    &mut chosen,
                                                    Some(k),
                                                    k.to_string(),
                                                );
                                            }
                                        });
                                    if chosen != key {
                                        action = Some(Action::Key(tool, chosen));
                                    }
                                    if let Some(Err(err)) = self.hotkeys.get(&tool) {
                                        if ui.button("Retry").on_hover_text(err).clicked() {
                                            action = Some(Action::Key(tool, key));
                                        }
                                        ui.colored_label(t.warning, "In use");
                                    }
                                }
                            });
                            if tab == 4 {
                                return;
                            }
                            ui.add(Label::new(p::small(t, e.detail)).truncate())
                                .on_hover_text(e.detail);
                            ui.horizontal(|ui| {
                                let running = self.running.iter().any(|(k, _)| *k == tool);
                                let label = if running {
                                    "Show"
                                } else if e.workspace.is_some() {
                                    "Open \u{2197}"
                                } else {
                                    "Open"
                                };
                                if p::primary(ui, t, label).clicked() {
                                    action = Some(Action::Open(tool));
                                }
                                if ui.button(self.favorite(tool)).clicked() {
                                    action = Some(Action::Favorite(tool));
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(p::small(t, GROUPS[e.group]));
                                });
                            });
                        });
                    }
                });
            }
        });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_rebind_preserves_both_actions() {
        let mut p = Preferences::default();
        p.assign(Tool::Board, Some('B')).unwrap();
        p.assign(Tool::Awake, Some('A')).unwrap();
        assert!(p.assign(Tool::Awake, Some('B')).is_err());
        assert_eq!(p.shortcuts[&'A'], Tool::Awake);
        assert_eq!(p.shortcuts[&'B'], Tool::Board);
    }

    #[test]
    fn recent_list_is_unique_and_respects_opt_out() {
        let mut p = Preferences {
            remember: true,
            ..Default::default()
        };
        for t in [Tool::Lens, Tool::Text, Tool::Lens] {
            p.used(t);
        }
        p.remember = false;
        p.used(Tool::Peek);
        assert_eq!(p.recent, [Tool::Lens, Tool::Text]);
    }

    #[test]
    fn sets_cannot_reopen_themselves_or_duplicate_workspaces() {
        assert!(validate_set("Project", &[Tool::Lens, Tool::Canvas]).is_ok());
        assert!(validate_set("Loop", &[Tool::Sets]).is_err());
        assert!(validate_set("Duplicates", &[Tool::Lens, Tool::Lens]).is_err());
    }
}
