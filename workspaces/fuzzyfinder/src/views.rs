use crate::{
    FIND, FOLDERS, Finder,
    scan::Stage,
    search::{Hit, Kind, Query},
    worker::Command,
};
use pulse_ui::{
    self as ui_kit, Palette, bold,
    egui::{self, *},
    small,
};

const RESULT_HEIGHT: f32 = 58.;

fn field(ui: &mut Ui, id: &str, text: &mut String, hint: &str, width: f32) -> Response {
    ui.add(
        TextEdit::singleline(text)
            .id(Id::new(id))
            .hint_text(hint)
            .char_limit(256)
            .desired_width(width.max(90.))
            .min_size(vec2(0., 36.))
            .margin(Margin::symmetric(9, 7)),
    )
}

fn marked(ui: &Ui, t: Palette, rect: Rect, text: &str, offset: usize, marks: &[u32], title: bool) {
    if rect.width() < 2. {
        return;
    }
    let mut job = egui::text::LayoutJob::default();
    let mut from = 0;
    let mut highlighted = false;
    let mut append = |s: &str, highlight| {
        if !s.is_empty() {
            job.append(
                s,
                0.,
                TextFormat {
                    font_id: if title {
                        bold(15.)
                    } else {
                        FontId::proportional(13.)
                    },
                    color: if highlight {
                        t.accent
                    } else if title {
                        t.ink
                    } else {
                        t.sub
                    },
                    underline: if highlight {
                        Stroke::new(1_f32, t.accent)
                    } else {
                        Stroke::NONE
                    },
                    ..Default::default()
                },
            );
        }
    };
    let mut next = marks.partition_point(|&index| (index as usize) < offset);
    for (n, (i, _)) in text.char_indices().enumerate() {
        let on = marks.get(next).is_some_and(|&v| v as usize == n + offset);
        next += usize::from(on);
        if highlighted != on {
            append(&text[from..i], highlighted);
            from = i;
            highlighted = on;
        }
    }
    append(&text[from..], highlighted);
    job.wrap.max_width = rect.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    let at = Align2::LEFT_CENTER
        .align_size_within_rect(galley.size(), rect)
        .min;
    ui.painter().with_clip_rect(rect).galley(at, galley, t.ink);
}

fn result(ui: &mut Ui, t: Palette, hit: &Hit, selected: bool) -> Response {
    let (r, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), RESULT_HEIGHT), Sense::click());
    let entry = &hit.entry;
    response.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::SelectableLabel,
            true,
            selected,
            entry.relative.as_ref(),
        )
    });
    let paint = ui.painter();
    let fill = if selected {
        t.hover
    } else if response.hovered() || response.has_focus() {
        t.surface
    } else {
        t.panel
    };
    paint.rect_filled(r, ui_kit::RADIUS, fill);
    if selected {
        paint.rect_filled(
            Rect::from_min_size(r.min + vec2(0., 9.), vec2(3., 40.)),
            2,
            t.accent,
        );
    }
    let icon = if entry.directory {
        "\u{e8b7}"
    } else {
        "\u{e8a5}"
    };
    paint.text(
        r.min + vec2(21., 19.),
        Align2::CENTER_CENTER,
        icon,
        ui_kit::symbol(16.),
        if entry.directory { t.accent } else { t.sub },
    );
    paint.text(
        r.min + vec2(21., 40.),
        Align2::CENTER_CENTER,
        format!("#{}", entry.root + 1),
        bold(11.),
        t.sub,
    );
    let row = |y| Rect::from_min_size(r.min + vec2(42., y), vec2((r.width() - 51.).max(1.), 21.));
    let name = entry.name();
    let parent = &entry.relative[..entry.relative.len() - name.len()];
    marked(
        ui,
        t,
        row(7.),
        name,
        parent.chars().count(),
        &hit.marks,
        true,
    );
    if parent.is_empty() {
        ui_kit::text(
            ui,
            row(30.),
            "Root folder",
            FontId::proportional(13.),
            t.sub,
            Align::Min,
        );
    } else {
        marked(ui, t, row(30.), parent, 0, &hit.marks, false);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

impl Finder {
    fn heading(&mut self, ui: &mut Ui, title: &str) {
        let t = self.shell.t;
        ui_kit::header(ui, title, |ui| {
            if ui_kit::primary(ui, t, "Add folders…")
                .on_hover_text("Ctrl+O")
                .clicked()
            {
                self.pick();
            }
            if !self.roots.is_empty() {
                if self.snapshot.progress.stage == Stage::Scanning {
                    if ui
                        .button("Stop")
                        .on_hover_text("Keep results indexed so far")
                        .clicked()
                    {
                        self.send(Command::Stop);
                    }
                } else if ui
                    .button("Rescan")
                    .on_hover_text("Refresh folder contents  (F5)")
                    .clicked()
                {
                    self.refresh(true);
                }
            }
            if self.page == FIND {
                ui.checkbox(&mut self.show_preview, "Preview")
                    .on_hover_text("Toggle text preview  (F4)");
            }
        });
    }

    fn progress(&mut self, ui: &mut Ui) {
        let p = &self.snapshot.progress;
        let t = self.shell.t;
        let status = match p.stage {
            Stage::Scanning => "Indexing",
            Stage::Ready => "Indexed",
            Stage::Cancelled => "Stopped • partial index",
            Stage::Limited => "Limit reached • partial index",
        };
        ui.horizontal(|ui| {
            let roots = self.roots.len();
            if self.page == FIND
                && ui
                    .button(format!(
                        "{roots} {}",
                        if roots == 1 { "root" } else { "roots" }
                    ))
                    .on_hover_text("Manage folders and ignore rules")
                    .clicked()
            {
                self.page = FOLDERS;
            }
            if p.stage == Stage::Scanning {
                ui.spinner();
            }
            if p.errors != 0
                && self.page == FIND
                && ui
                    .button(RichText::new(format!("{} issues", p.errors)).color(t.warning))
                    .on_hover_text("See paths and recovery options")
                    .clicked()
            {
                self.page = FOLDERS;
            }
            let message = format!(
                "{status}   •   {} files   •   {} folders   •   {} skipped",
                p.files, p.folders, p.skipped
            );
            let color = if matches!(p.stage, Stage::Limited | Stage::Cancelled) {
                t.warning
            } else {
                t.sub
            };
            ui.add(Label::new(small(t, &message).color(color)).truncate())
                .on_hover_text(message);
        });
    }

    fn fields(&mut self, ui: &mut Ui) {
        let previous = self.query.clone();
        let t = self.shell.t;
        ui.horizontal(|ui| {
            let r = field(
                ui,
                "query",
                &mut self.query.text,
                "Type part of a file or path…",
                ui.available_width() - 257.,
            );
            if std::mem::take(&mut self.focus_search) {
                r.request_focus();
            }
            ui.spacing_mut().combo_width = 112.;
            ComboBox::from_id_salt("kind")
                .width(112.)
                .selected_text(self.query.kind.label())
                .show_ui(ui, |ui| {
                    for kind in [Kind::All, Kind::Files, Kind::Folders] {
                        ui.selectable_value(&mut self.query.kind, kind, kind.label());
                    }
                });
            ui.toggle_value(&mut self.query.case, "Aa")
                .on_hover_text("Case-sensitive fuzzy search");
            if ui_kit::glyph_button(ui, "\u{e711}", "Reset query and filters  (Esc)").clicked() {
                self.query = Query::default();
                self.focus_search = true;
            }
        });
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 157.) / 2.;
            ui.label(small(t, "Include"));
            field(
                ui,
                "include",
                &mut self.query.include,
                "*.rs; docs/**",
                width,
            )
            .on_hover_text("Match any of these name or root-relative path globs. Separate with ;");
            ui.label(small(t, "Exclude"));
            field(
                ui,
                "exclude",
                &mut self.query.exclude,
                "*.bak; **/old/**",
                width,
            )
            .on_hover_text("Hide matching items. Exclude takes priority over Include.");
        });
        if self.query != previous {
            self.refresh(false);
        }
    }

    fn actions(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui.horizontal(|ui| {
            let count = self.snapshot.matches;
            if self.snapshot.id != self.revision
                || self.snapshot.searched < self.snapshot.progress.count()
            {
                ui.spinner();
                ui.label(small(t, "Ranking…"));
            } else {
                let text = if count > self.snapshot.hits.len() {
                    format!("Top {} of {count}", self.snapshot.hits.len())
                } else {
                    format!("{count} {}", if count == 1 { "match" } else { "matches" })
                };
                ui_kit::badge(ui, t, &text);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(self.entry().is_some(), |ui| {
                    if ui
                        .button("Reveal in Explorer")
                        .on_hover_text("Select without opening  (Enter)")
                        .clicked()
                    {
                        self.reveal();
                    }
                    if ui
                        .button("Copy path")
                        .on_hover_text("Ctrl+Shift+C")
                        .clicked()
                    {
                        self.copy(ui.ctx());
                    }
                });
            });
        });
    }

    fn list(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let height = ui.available_height();
        ui.spacing_mut().item_spacing.y = 4.;
        let mut area = ScrollArea::vertical()
            .id_salt("matches")
            .max_height(height)
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.jump) {
            let center = (self.selected as f32 + 0.5) * (RESULT_HEIGHT + 4.);
            area = area.vertical_scroll_offset((center - height * 0.5).max(0.));
        }
        area.show_rows(ui, RESULT_HEIGHT, self.snapshot.hits.len(), |ui, range| {
            for i in range {
                let hit = &self.snapshot.hits[i];
                let r = result(ui, t, hit, i == self.selected)
                    .on_hover_text(self.location(&hit.entry).display().to_string());
                if r.clicked() {
                    self.selected = i;
                    self.pinned = true;
                    self.focus_search = true;
                }
            }
        });
    }

    fn preview_panel(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let Some(entry) = self.entry() else { return };
        let path = self.location(entry);
        let directory = entry.directory;
        let height = (ui.available_height() - 34.).max(40.);
        ui_kit::panel(ui, t, |ui| {
            ui.set_min_height(height);
            ui.set_max_height(height);
            let mut area = ScrollArea::vertical().id_salt("preview").max_height(height);
            if std::mem::take(&mut self.fresh_preview) {
                area = area.vertical_scroll_offset(0.);
            }
            area.show(ui, |ui| {
                ui.label(
                    small(t, if directory { "FOLDER" } else { "TEXT PREVIEW" }).color(t.accent),
                );
                ui.add(
                    Label::new(path.display().to_string())
                        .wrap()
                        .selectable(true),
                );
                ui.separator();
                if directory {
                    ui.label(small(t, "Use Reveal to select this folder in Explorer."));
                } else if let Some(preview) = &self.preview
                    && preview.path == path
                {
                    match &preview.result {
                        Ok(sample) => {
                            let suffix = if sample.clipped {
                                "   •   preview truncated"
                            } else {
                                ""
                            };
                            ui.label(small(t, format!("{}{suffix}", ui_kit::bytes(sample.size))));
                            match &sample.text {
                                None => {
                                    ui.label(small(t, "Binary or unsupported text encoding."));
                                }
                                Some(s) if s.is_empty() => {
                                    ui.label(small(t, "Empty file."));
                                }
                                Some(s) => {
                                    ui.add(
                                        Label::new(RichText::new(s).monospace())
                                            .wrap()
                                            .selectable(true),
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            ui.colored_label(t.warning, format!("Preview unavailable: {e}"));
                            ui.label(small(t, "Rescan if the item has moved."));
                        }
                    }
                } else {
                    ui.spinner();
                }
            });
        });
    }

    pub fn find(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        self.heading(ui, "Find");
        if self.roots.is_empty() {
            ui.add_space(28.);
            ui_kit::empty(
                ui,
                t,
                "\u{e721}",
                "Drop folders here to start",
                "Or choose one or more local folders with Ctrl+O. Search file and folder names or parts of their paths, in order.",
            );
            ui.add_space(8.);
            ui_kit::panel(ui, t, |ui| {
                ui.label(ui_kit::section("Local to this session"));
                ui.label("The index stays in memory. No background service, uploads or saved search history.");
                ui.label(small(
                    t,
                    "Hidden items, links and common build folders are skipped by default.",
                ));
                if ui.button("Review ignore rules").clicked() {
                    self.page = FOLDERS;
                }
            });
            return;
        }
        self.progress(ui);
        self.fields(ui);
        self.actions(ui);
        if let Some(error) = &self.snapshot.error {
            ui.add(Label::new(RichText::new(error).color(t.danger)).wrap());
            return;
        }
        if self.snapshot.hits.is_empty() {
            let p = &self.snapshot.progress;
            let message = if self.snapshot.id != self.revision || p.stage == Stage::Scanning {
                "Looking for matches…"
            } else if p.count() == 0 {
                "Nothing indexed. Check Folders for issues or change the ignore rules, then rescan."
            } else {
                "No matches. Shorten your search or press Esc to reset the filters."
            };
            ui_kit::panel(ui, t, |ui| {
                ui.label(message);
            });
            return;
        }
        let size = ui.available_size();
        if self.show_preview {
            ui.horizontal_top(|ui| {
                let width = (size.x - ui.spacing().item_spacing.x) * 0.56;
                ui.allocate_ui_with_layout(
                    vec2(width, size.y),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(width);
                        self.list(ui);
                    },
                );
                let remaining = ui.available_width();
                ui.allocate_ui_with_layout(
                    vec2(remaining, size.y),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(remaining);
                        self.preview_panel(ui);
                    },
                );
            });
        } else {
            self.list(ui);
        }
    }

    pub fn folders(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        self.heading(ui, "Folders");
        if !self.roots.is_empty() {
            self.progress(ui);
        }
        ScrollArea::vertical().id_salt("folders").show(ui, |ui| {
            let before = self.options;
            ui_kit::panel(ui, t, |ui| {
                ui.label(ui_kit::section("Index rules"));
                ui.checkbox(&mut self.options.include_hidden, "Include hidden files and dot folders");
                ui.checkbox(&mut self.options.ignore_build, "Skip build outputs and caches")
                    .on_hover_text("Includes node_modules, target, build, dist, obj, venv and common caches.");
                ui.checkbox(&mut self.options.use_ignores, "Respect local .gitignore and .ignore files");
                ui.label(small(t, "Changes trigger a rescan. Links, offline placeholders, system items and network drives are always skipped."));
            });
            if before != self.options && !self.roots.is_empty() { self.refresh(true); }
            if !self.snapshot.progress.issues.is_empty() {
                ui_kit::panel(ui, t, |ui| {
                    let p = &self.snapshot.progress;
                    ui.colored_label(t.warning, format!("{} issues • showing first {}", p.errors, p.issues.len()));
                    for issue in &p.issues { ui.add(Label::new(small(t, issue)).wrap()); }
                    ui.label("Remove unavailable folders or check access and rescan.");
                });
            }
            if self.snapshot.progress.stage == Stage::Limited {
                ui.colored_label(t.warning, "Index limit reached. Pick narrower folders to include omitted items.");
            }
            ui.horizontal(|ui| {
                ui.label(ui_kit::section(format!("Search roots  ({})", self.roots.len())));
                if !self.roots.is_empty() && ui.button("Clear list").clicked() {
                    self.roots.clear();
                    self.refresh(true);
                }
            });
            ui.label(small(t, "Drop folders here or use Ctrl+O. Removing a root never changes files on disk."));
            let mut remove = None;
            for (n, root) in self.roots.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui_kit::badge(ui, t, &format!("#{}", n + 1));
                    if ui_kit::glyph_button(ui, "\u{e711}", "Remove root").clicked() { remove = Some(n); }
                    ui.add(Label::new(root.display().to_string()).wrap());
                });
            }
            if let Some(i) = remove {
                self.roots.remove(i);
                self.refresh(true);
            }
        });
    }

    pub fn shortcuts(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui_kit::header(ui, "Shortcuts", |ui| {
            if ui.button("Back to Find").clicked() {
                self.page = FIND;
                self.focus_search = true;
            }
        });
        ScrollArea::vertical().id_salt("guide").show(ui, |ui| {
            ui_kit::panel(ui, t, |ui| {
                for (key, action) in [
                    ("Ctrl+O", "Add local folders"), ("Ctrl+F", "Focus search"),
                    ("Up / Down", "Select a result while searching"), ("Page Up / Down", "Move six results"),
                    ("Ctrl+Home / End", "First / last result"), ("Enter", "Reveal selection in Explorer"),
                    ("Ctrl+Shift+C", "Copy the full path"), ("F4", "Toggle safe preview"),
                    ("F5", "Rebuild index"), ("Esc", "Reset filters or return to Find"),
                    ("Ctrl+B", "Toggle sidebar"),
                ] {
                    ui_kit::property(ui, t, key, action);
                }
            });
            ui_kit::panel(ui, t, |ui| {
                ui.label(ui_kit::section("Matching"));
                ui.label("Type letters in order: rpt can find report.txt. Exact file names rank first, then fuzzy names, then relative paths. Underlines show the letters used.");
                ui.label("Glob filters ignore case. Use *.rs;*.toml for names, src/** for a subtree or **/old/** to exclude nested paths. Exclude wins.");
                ui.label(small(t, "Only the best 1,000 results are shown. Preview reads at most 32 KiB plus one byte; no file is launched."));
            });
        });
    }
}
