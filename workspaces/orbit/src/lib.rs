mod desktop;
mod favorites;
mod launcher;
mod project;
mod restore;
mod workspaces;
use desktop::{Catalog, Previews, Window};
use pulse_ui::{self as p, eframe, egui::*, native};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    sync::Arc,
    time::{Duration, Instant},
};

const QUICK_LAUNCH: usize = 5;
const SHORTCUTS: usize = 6;
const PAGES: [(&str, &str); 7] = [
    ("\u{e8a6}", "Windows"),
    ("\u{e8b7}", "Workspaces"),
    ("\u{e7f4}", "Applications"),
    ("\u{e7f8}", "Displays"),
    ("\u{e7c4}", "Desktops"),
    ("\u{e734}", "Quick launch"),
    ("\u{e765}", "Shortcuts"),
];
type Assignments = BTreeMap<String, String>;
struct Results {
    page: usize,
    query: String,
    groups: BTreeMap<String, Vec<usize>>,
    order: Vec<usize>,
}
enum Dialog {
    Workspace(String, String),
    Close(Window),
}
struct Orbit {
    shell: p::Shell,
    hwnd: isize,
    catalog: Catalog,
    windows: Vec<Window>,
    results: Option<Arc<Results>>,
    previews: Previews,
    search_key: Option<native::Hotkey>,
    cycle_key: Option<native::Hotkey>,
    tab_key: Option<native::Hotkey>,
    labels: Assignments,
    projects: workspaces::Projects,
    launcher: launcher::Launcher,
    page: usize,
    list: bool,
    query: String,
    focus: bool,
    selected: Option<isize>,
    previous: Option<isize>,
    cycling: bool,
    steps: usize,
    dialog: Option<Dialog>,
    refresh: Instant,
    was_focused: bool,
    loading: bool,
}

fn groups(
    windows: &[Window],
    labels: &Assignments,
    page: usize,
    query: &str,
) -> BTreeMap<String, Vec<usize>> {
    let mut groups = BTreeMap::new();
    let query = query.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    for (i, w) in windows.iter().enumerate() {
        let workspace = labels.get(&w.key).map_or("Unassigned", String::as_str);
        if !words.is_empty() {
            let label = workspace.to_lowercase();
            if !words
                .iter()
                .all(|q| w.search.contains(q) || label.contains(q))
            {
                continue;
            }
        }
        let name = match page {
            1 => workspace,
            2 => &w.app,
            3 => &w.screen,
            4 => &w.desktop,
            _ => "",
        };
        groups
            .entry(name.to_owned())
            .or_insert_with(Vec::new)
            .push(i);
    }
    groups
}

fn cycle(windows: &[Window], from: Option<isize>, steps: usize) -> Option<isize> {
    if windows.is_empty() {
        return None;
    }
    let pos = windows
        .iter()
        .position(|w| Some(w.handle) == from)
        .unwrap_or(windows.len() - 1);
    Some(windows[(pos + steps) % windows.len()].handle)
}

fn browser_keys(search: &Response, cols: usize) -> (isize, bool) {
    // has_focus locks the same egui context as input_mut.
    let editing = search.has_focus();
    search.ctx.input_mut(|i| {
        let delta = if i.consume_key(Modifiers::SHIFT, Key::Tab) {
            -1
        } else if i.consume_key(Modifiers::NONE, Key::Tab) {
            1
        } else if i.key_pressed(Key::ArrowUp) {
            -(cols as isize)
        } else if i.key_pressed(Key::ArrowDown) {
            cols as isize
        } else if !editing && i.key_pressed(Key::ArrowLeft) {
            -1
        } else if !editing && i.key_pressed(Key::ArrowRight) {
            1
        } else {
            0
        };
        (delta, i.key_pressed(Key::Enter))
    })
}

impl Orbit {
    fn new(cc: &eframe::CreationContext<'_>, shell: p::Shell) -> Self {
        let hwnd = native::window(cc);
        let ctx = &cc.egui_ctx;
        let labels = fs::read(shell.dir.join("workspaces.json"))
            .ok()
            .and_then(|s| serde_json::from_slice(&s).ok())
            .unwrap_or_default();
        let prefs = fs::read(shell.dir.join("switcher")).unwrap_or_default();
        let search_key = native::Hotkey::register(
            ctx,
            hwnd,
            native::MOD_CONTROL | native::MOD_ALT,
            b'O' as u32,
        )
        .ok();
        let cycle_key = native::Hotkey::register(ctx, hwnd, native::MOD_ALT, b'Q' as u32).ok();
        let tab_key = if prefs.get(1) == Some(&1) {
            native::Hotkey::register(ctx, hwnd, native::MOD_ALT, 9).ok()
        } else {
            None
        };
        Self {
            projects: workspaces::Projects::load(&shell.dir),
            launcher: launcher::Launcher::load(&shell.dir),
            shell,
            hwnd,
            catalog: Catalog::start(ctx),
            windows: Vec::new(),
            results: None,
            previews: Previews::default(),
            search_key,
            cycle_key,
            tab_key,
            labels,
            page: 0,
            list: prefs.first() == Some(&1),
            query: String::new(),
            focus: true,
            selected: None,
            previous: None,
            cycling: false,
            steps: 0,
            dialog: None,
            refresh: Instant::now(),
            was_focused: false,
            loading: true,
        }
    }
    fn save(&mut self) {
        if let Err(e) = p::save(
            &self.shell.dir.join("switcher"),
            [self.list as u8, self.tab_key.is_some() as u8],
        ) {
            self.shell.notice(e.to_string());
        }
    }
    fn switch(&mut self, ctx: &Context, handle: isize) {
        self.cycling = false;
        self.steps = 0;
        if self
            .windows
            .iter()
            .find(|w| w.handle == handle)
            .is_some_and(Window::activate)
        {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            self.previous = None;
        } else {
            self.shell
                .notice("Windows could not activate that window. Check its desktop or refresh.");
            self.catalog.refresh();
        }
    }
    fn shortcuts(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::panel(ui, t, |ui| {
            ui.label(p::section("Quick switch"));
            p::property(
                ui,
                t,
                "Alt+Q",
                if self.cycle_key.is_some() {
                    "Hold Alt, tap Q to cycle, release Alt to switch"
                } else {
                    "Unavailable: shortcut in use"
                },
            );
            p::property(
                ui,
                t,
                "Ctrl+Alt+O",
                if self.search_key.is_some() {
                    "Bring up Orbit and search"
                } else {
                    "Unavailable: shortcut in use"
                },
            );
            p::property(ui, t, "Arrows / Tab", "Select a window");
            p::property(ui, t, "Enter / Esc", "Switch / return to previous window");
            p::property(ui, t, "Ctrl+F / Ctrl+B", "Search / toggle icon rail");
            p::property(
                ui,
                t,
                "Ctrl+L",
                "Quick launch / Windows with the same search",
            );
            p::property(
                ui,
                t,
                "Ctrl+N / F2",
                "Add / edit a favorite in Quick launch",
            );
            p::property(
                ui,
                t,
                "Ctrl+Enter",
                "Save a favorite or confirm Launch once",
            );
            p::property(ui, t, "Ctrl+Shift+S", "Choose windows for a project layout");
            ui.separator();
            ui.label("Alt+Tab remains with Windows unless you opt in and Windows accepts the shortcut. Closing Orbit frees all shortcuts.");
            let mut tab = self.tab_key.is_some();
            if ui
                .checkbox(&mut tab, "Use Alt+Tab for quick switch")
                .changed()
            {
                self.tab_key = if tab {
                    native::Hotkey::register(ui.ctx(), self.hwnd, native::MOD_ALT, 9).ok()
                } else {
                    None
                };
                if tab && self.tab_key.is_none() {
                    self.shell
                        .notice("Alt+Tab is reserved on this PC. Use Alt+Q instead.");
                }
                self.save();
            }
        });
        p::panel(ui, t, |ui| {
            ui.label(p::section("Workspaces"));
            ui.label("Use Save project to capture a layout. In Projects, preview a restore before moving windows on this desktop.");
            ui.label("Right-click a window to assign its application to an app group. Grouping alone never moves windows. Clear the name to unassign.");
            if self.labels.is_empty() {
                ui.label(p::small(t, "No saved assignments."));
            }
            for (key, label) in &self.labels {
                ui.horizontal(|ui| {
                    if ui.button("Edit").clicked() {
                        self.dialog = Some(Dialog::Workspace(key.clone(), label.clone()));
                    }
                    ui.label(label);
                    ui.add(Label::new(p::small(t, key)).truncate())
                        .on_hover_text(key);
                });
            }
        });
    }
    fn modal(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let t = self.shell.t;
        let closed = match &mut dialog {
            Dialog::Workspace(key, name) => p::dialog(ctx, t, "Application workspace", |ui| {
                ui.add(Label::new(p::small(t, key.as_str())).wrap());
                ui.add(
                    TextEdit::singleline(name)
                        .hint_text("Workspace name")
                        .char_limit(48)
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 8)),
                );
                ui.horizontal_wrapped(|ui| {
                    for label in self
                        .labels
                        .values()
                        .collect::<std::collections::BTreeSet<_>>()
                    {
                        if ui.selectable_label(label == name, label).clicked() {
                            name.clone_from(label);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if p::primary(
                        ui,
                        t,
                        if name.trim().is_empty() {
                            "Unassign"
                        } else {
                            "Save"
                        },
                    )
                    .clicked()
                    {
                        let mut labels = self.labels.clone();
                        if name.trim().is_empty() {
                            labels.remove(key);
                        } else {
                            labels.insert(key.clone(), name.trim().into());
                        }
                        match p::save(
                            &self.shell.dir.join("workspaces.json"),
                            serde_json::to_vec(&labels).unwrap(),
                        ) {
                            Ok(()) => {
                                self.labels = labels;
                                self.results = None;
                                return true;
                            }
                            Err(e) => self.shell.notice(e.to_string()),
                        }
                    }
                    ui.button("Cancel").clicked()
                })
                .inner
            }),
            Dialog::Close(window) => {
                p::dialog(ctx, t, "Ask this window to close?", |ui| {
                    ui.label(&window.title);
                    ui.label(p::small(t,"The app can ask to save unsaved work. Orbit will not terminate the process."));
                    ui.horizontal(|ui| {
                        if ui
                            .button(RichText::new("Close window").color(t.danger))
                            .clicked()
                        {
                            if !window.close() {
                                self.shell
                                    .notice("Windows could not send the close request.");
                            }
                            self.catalog.refresh();
                            return true;
                        }
                        ui.button("Cancel").clicked()
                    })
                    .inner
                })
            }
        };
        if !closed {
            self.dialog = Some(dialog);
        }
    }
    fn events(&mut self, ctx: &Context) {
        let open = self.search_key.as_ref().and_then(native::Hotkey::take);
        let quick = self
            .cycle_key
            .as_ref()
            .and_then(native::Hotkey::take)
            .or_else(|| self.tab_key.as_ref().and_then(native::Hotkey::take));
        if let Some(from) = open.or(quick)
            && self.dialog.is_none()
        {
            if from != self.hwnd {
                self.previous = Some(from);
            }
            self.page = 0;
            self.query.clear();
            self.focus = open.is_some();
            if open.is_some() {
                self.cycling = false;
                self.steps = 0;
                self.selected = None;
            } else if self.cycling && self.steps == 0 {
                self.selected = cycle(&self.windows, self.selected, 1);
            } else {
                self.cycling = true;
                self.steps += 1;
            }
            self.refresh = Instant::now();
        }
        if let Some(snapshot) = self.catalog.result.take() {
            self.previews.refresh_sizes();
            match snapshot {
                Ok(windows) if self.windows != windows => {
                    self.windows = windows;
                    self.results = None;
                }
                Ok(_) => {}
                Err(error) => {
                    self.shell.notice(error);
                    self.steps = 0;
                    self.cycling = false;
                }
            }
            self.loading = false;
            if self.steps > 0 {
                self.selected = cycle(&self.windows, self.previous, self.steps);
                self.steps = 0;
            }
        }
        if self.cycling {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.cycling = false;
                self.steps = 0;
            } else if !desktop::alt_down() && self.steps == 0 {
                self.cycling = false;
                if let Some(id) = self.selected {
                    self.switch(ctx, id);
                }
            } else if self.steps == 0 {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        }
        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused {
            self.refresh = Instant::now();
        }
        self.was_focused = focused;
        if self.steps > 0 || self.loading || (focused && self.page != SHORTCUTS) {
            if Instant::now() >= self.refresh {
                self.catalog.refresh();
                self.refresh = Instant::now() + Duration::from_secs(2);
            }
            ctx.request_repaint_after(self.refresh.saturating_duration_since(Instant::now()));
        }
    }
    fn browser(&mut self, ui: &mut Ui, visible: &mut HashMap<isize, Rect>) {
        let t = self.shell.t;
        let search = p::filter_bar(
            ui,
            t,
            &mut self.query,
            if self.page == 0 {
                "Find a window   /   Ctrl+L for Quick launch"
            } else {
                "Find a window, workspace or application   Ctrl+F"
            },
            &format!("{} windows", self.windows.len()),
        );
        if self.focus {
            search.request_focus();
            self.focus = false;
        }
        if self
            .results
            .as_ref()
            .is_none_or(|r| r.page != self.page || r.query != self.query)
        {
            let groups = groups(&self.windows, &self.labels, self.page, &self.query);
            self.results = Some(Arc::new(Results {
                page: self.page,
                query: self.query.clone(),
                order: groups.values().flatten().copied().collect(),
                groups,
            }));
        }
        let results = self.results.as_ref().unwrap().clone();
        let order = &results.order;
        if order.is_empty() {
            p::empty(
                ui,
                t,
                "\u{e721}",
                if self.loading {
                    "Reading windows"
                } else {
                    "No matching windows"
                },
                "Only visible application windows are listed. Try a different search.",
            );
            return;
        }
        let cols = if self.list {
            1
        } else {
            ((ui.available_width() / 280.).floor() as usize).max(1)
        };
        let mut pos = order
            .iter()
            .position(|&i| Some(self.windows[i].handle) == self.selected)
            .unwrap_or(0);
        let mut moved = search.changed() || self.cycling;
        if search.changed() {
            pos = 0;
        }
        if self.dialog.is_none() && !Popup::is_any_open(ui.ctx()) && !self.cycling {
            let (delta, enter) = browser_keys(&search, cols);
            if delta != 0 {
                moved = true;
                pos = if delta.unsigned_abs() >= order.len() {
                    (pos as isize + delta.signum()).rem_euclid(order.len() as isize) as usize
                } else {
                    (pos as isize + delta).rem_euclid(order.len() as isize) as usize
                };
            }
            if enter {
                self.switch(ui.ctx(), self.windows[order[pos]].handle);
            }
        }
        self.selected = Some(self.windows[order[pos]].handle);
        let mut switch = None;
        ScrollArea::vertical()
            .id_salt((self.page, self.list))
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                let width = (ui.available_width()
                    - ui.spacing().item_spacing.x * (cols - 1) as f32)
                    / cols as f32;
                for (group, ids) in &results.groups {
                    if !group.is_empty() {
                        ui.horizontal(|ui| {
                            ui.label(p::section(group));
                            p::badge(ui, t, &ids.len().to_string());
                        });
                    }
                    for row in ids.chunks(cols) {
                        ui.horizontal(|ui| {
                            for &i in row {
                                let w = &self.windows[i];
                                let selected = self.selected == Some(w.handle);
                                let r = ui
                                    .push_id((w.handle, w.pid), |ui| {
                                        let details = || {
                                            format!(
                                                "{}   /   {}   /   {}{}",
                                                w.app,
                                                w.screen,
                                                self.labels.get(&w.key).unwrap_or(&w.desktop),
                                                if w.minimized { "   /   Minimized" } else { "" }
                                            )
                                        };
                                        if self.list {
                                            return p::item(ui, t, &w.title, &details(), selected);
                                        }
                                        let (rect, r) = ui
                                            .allocate_exact_size(vec2(width, 216.), Sense::click());
                                        r.widget_info(|| {
                                            WidgetInfo::selected(
                                                WidgetType::SelectableLabel,
                                                true,
                                                selected,
                                                &w.title,
                                            )
                                        });
                                        if ui.is_rect_visible(rect) {
                                            let fill = if selected {
                                                t.hover
                                            } else if r.hovered() {
                                                t.surface
                                            } else {
                                                t.panel
                                            };
                                            ui.painter().rect_filled(rect, p::CARD, fill);
                                            let stroke = if selected || r.has_focus() {
                                                Stroke::new(2_f32, t.accent)
                                            } else {
                                                Stroke::new(1_f32, t.line)
                                            };
                                            ui.painter().rect_stroke(
                                                rect,
                                                p::CARD,
                                                stroke,
                                                StrokeKind::Inside,
                                            );
                                            let thumb = Rect::from_min_max(
                                                rect.min + vec2(10., 10.),
                                                rect.max - vec2(10., 64.),
                                            );
                                            ui.painter().rect_filled(thumb, p::RADIUS, t.base);
                                            ui.painter().text(
                                                thumb.center(),
                                                Align2::CENTER_CENTER,
                                                "\u{e8b2}",
                                                p::symbol(24.),
                                                t.sub,
                                            );
                                            if ui.clip_rect().contains_rect(thumb) {
                                                visible.insert(w.handle, thumb);
                                            }
                                            let line = |offset| {
                                                Rect::from_min_size(
                                                    pos2(
                                                        rect.left() + p::GAP,
                                                        rect.bottom() - offset,
                                                    ),
                                                    vec2(rect.width() - p::GAP * 2., 24.),
                                                )
                                            };
                                            p::text(
                                                ui,
                                                line(58.),
                                                &w.title,
                                                p::bold(p::BODY),
                                                if selected { t.accent } else { t.ink },
                                                Align::Min,
                                            );
                                            p::text(
                                                ui,
                                                line(32.),
                                                &details(),
                                                FontId::proportional(p::CAPTION),
                                                t.sub,
                                                Align::Min,
                                            );
                                        }
                                        r.on_hover_cursor(CursorIcon::PointingHand)
                                    })
                                    .inner;
                                if moved && selected {
                                    r.scroll_to_me(None);
                                }
                                if r.clicked() {
                                    switch = Some(w.handle);
                                }
                                if r.secondary_clicked() {
                                    self.selected = Some(w.handle);
                                }
                                r.context_menu(|ui| {
                                    ui.set_max_width(300.);
                                    ui.add(Label::new(&w.title).wrap());
                                    ui.label(p::small(
                                        t,
                                        format!("{}   /   PID {}", w.desktop, w.pid),
                                    ));
                                    ui.separator();
                                    if ui.button("Switch to window").clicked() {
                                        switch = Some(w.handle);
                                        ui.close();
                                    }
                                    if ui
                                        .add_enabled(
                                            !w.key.is_empty(),
                                            Button::new("Assign workspace"),
                                        )
                                        .clicked()
                                    {
                                        self.dialog = Some(Dialog::Workspace(
                                            w.key.clone(),
                                            self.labels.get(&w.key).cloned().unwrap_or_default(),
                                        ));
                                        ui.close();
                                    }
                                    if ui
                                        .add_enabled(!w.minimized, Button::new("Minimize"))
                                        .clicked()
                                    {
                                        if !w.minimize() {
                                            self.shell.notice("Could not minimize this window.");
                                        }
                                        self.catalog.refresh();
                                        ui.close();
                                    }
                                    if ui
                                        .button(RichText::new("Close window...").color(t.danger))
                                        .clicked()
                                    {
                                        self.dialog = Some(Dialog::Close(w.clone()));
                                        ui.close();
                                    }
                                });
                            }
                        });
                    }
                }
            });
        if let Some(id) = switch {
            self.switch(ui.ctx(), id);
        }
    }
}

impl eframe::App for Orbit {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let previous_page = self.page;
        self.events(ctx);
        if self.projects.poll(&mut self.shell) {
            self.catalog.refresh();
        }
        if self.dialog.is_none() && !self.cycling && !Popup::is_any_open(ctx) {
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::L)) {
                self.page = if self.page == QUICK_LAUNCH {
                    0
                } else {
                    QUICK_LAUNCH
                };
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::S)) {
                self.page = 1;
                self.projects.capture(ctx);
            }
        }
        if self.dialog.is_none()
            && !Popup::is_any_open(ctx)
            && ctx.input(|i| i.key_pressed(Key::Escape))
            && !(self.page == 1 && self.projects.back())
            && !(self.page == QUICK_LAUNCH && self.launcher.back())
        {
            if let Some(id) = self.previous.take() {
                self.switch(ctx, id);
            } else {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            }
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &PAGES,
            if self.cycle_key.is_some() {
                "Alt+Q    Switch"
            } else {
                "Check shortcuts"
            },
        );
        if previous_page == QUICK_LAUNCH && self.page != QUICK_LAUNCH {
            self.launcher.leave();
            self.focus = !self.cycling;
        }
        if self.launcher.poll(&mut self.shell) {
            self.catalog.refresh();
        }
        let t = self.shell.t;
        let mut visible = HashMap::new();
        p::body(t).show(ctx, |ui| {
            if self.page == QUICK_LAUNCH {
                if let Some(index) = self.launcher.show(
                    ui,
                    &mut self.shell,
                    self.hwnd,
                    &self.windows,
                    &self.labels,
                    &mut self.query,
                ) {
                    let w = &self.windows[index];
                    if native::executable(w.pid)
                        .is_some_and(|exe| exe.to_string_lossy().to_lowercase() == w.key)
                    {
                        self.switch(ctx, w.handle);
                    } else {
                        self.shell
                            .notice("Window changed or closed. Refreshing the list.");
                        self.catalog.refresh();
                    }
                }
                return;
            }
            p::header(ui, PAGES[self.page].1, |ui| {
                if self.page == 1
                    && self.projects.can_capture()
                    && p::primary(ui, t, "Save project…")
                        .on_hover_text("Ctrl+Shift+S")
                        .clicked()
                {
                    self.projects.capture(ctx);
                }
                if self.page != SHORTCUTS && !(self.page == 1 && self.projects.active) {
                    if ui.button("Refresh").clicked() {
                        self.catalog.refresh();
                    }
                    if ui
                        .button(if self.list { "Live grid" } else { "List view" })
                        .clicked()
                    {
                        self.list = !self.list;
                        self.save();
                    }
                    if self.page == 0 {
                        if ui
                            .button("Quick launch")
                            .on_hover_text("Search favorites   Ctrl+L")
                            .clicked()
                        {
                            self.page = QUICK_LAUNCH;
                            ctx.request_repaint();
                        }
                    } else if self.search_key.is_some() {
                        p::badge(ui, t, "Ctrl+Alt+O");
                    }
                }
            });
            if self.page == 1 {
                self.projects.tabs(ui);
                if self.projects.active {
                    self.projects.show(ui, &self.shell, self.hwnd, &self.labels);
                    return;
                }
            }
            if self.page == SHORTCUTS {
                ScrollArea::vertical().show(ui, |ui| self.shortcuts(ui));
            } else if self.page != QUICK_LAUNCH {
                self.browser(ui, &mut visible);
            }
        });
        if self.dialog.is_some()
            || Popup::is_any_open(ctx)
            || ctx.input(|i| i.viewport().minimized == Some(true))
        {
            visible.clear();
        }
        self.previews
            .sync(self.hwnd, &visible, ctx.pixels_per_point());
        self.modal(ctx);
        self.shell.finish(ctx);
    }
}
pub fn open() {
    p::run("Orbit", Orbit::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizontal_arrows_navigate_only_outside_the_search_field() {
        for (key, step) in [(Key::ArrowLeft, -1), (Key::ArrowRight, 1)] {
            let input = RawInput {
                events: vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            };
            let _ = Context::default().run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let search = ui.text_edit_singleline(&mut String::new());
                    search.request_focus();
                    assert_eq!(browser_keys(&search, 3), (0, false));
                    search.surrender_focus();
                    assert_eq!(browser_keys(&search, 3), (step, false));
                });
            });
        }
    }

    fn window(id: isize) -> Window {
        Window {
            handle: id,
            pid: id as u32,
            title: format!("Doc {id}"),
            class: "Editor".into(),
            key: format!("editor{id}"),
            app: "Editor".into(),
            screen: "Display 1".into(),
            desktop: "This desktop".into(),
            here: true,
            minimized: false,
            search: format!("editor doc {id}"),
        }
    }
    #[test]
    fn workspace_search_intersects_words_and_preserves_window_order() {
        let list = [window(3), window(1), window(2)];
        let labels = Assignments::from([
            ("editor1".into(), "Studio".into()),
            ("editor3".into(), "Studio".into()),
        ]);
        assert_eq!(groups(&list, &labels, 1, "STUD editor")["Studio"], [0, 1]);
        assert!(groups(&list, &labels, 1, "Studio 2").is_empty());
        assert_eq!(cycle(&list, Some(2), 1), Some(3));
        assert_eq!(cycle(&list[..2], None, 1), Some(3));
        assert_eq!(cycle(&list, Some(1), 5), Some(3));
        assert_eq!(cycle(&[], None, 1), None);
    }
}
