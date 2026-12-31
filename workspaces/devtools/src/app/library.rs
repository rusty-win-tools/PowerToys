use super::*;
use pulse_ui::{bold, small, symbol};

impl DevTools {
    pub(super) fn library(&mut self, ui: &mut Ui, t: Palette) -> Option<Action> {
        let mut action = None;
        let active = self.active_count();
        ui.horizontal(|ui| {
            ui.heading(if self.show_active {
                "Workspaces"
            } else {
                NAV[self.page].1
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if active > 0 {
                    if pulse_ui::glyph_button(ui, "\u{e74d}", "Clear all workspaces").clicked() {
                        action = Some(Action::ClearAll);
                    }
                    let label = if self.show_active {
                        "All tools".to_owned()
                    } else {
                        format!("In use · {active}")
                    };
                    if ui
                        .add(Button::new(label).selected(self.show_active))
                        .on_hover_text("Tools holding inputs or results in this session")
                        .clicked()
                    {
                        let show = !self.show_active;
                        self.browse(0);
                        self.show_active = show;
                    }
                }
                pulse_ui::badge(ui, t, "Offline");
            });
        });
        ui.label(small(t, "Work stays in memory until you clear it or close the app. Only favorites and appearance are remembered."));
        let previous = self.query.clone();
        let mut enter = false;
        ui.horizontal(|ui| {
            let w = ui.available_width();
            let response = pulse_ui::search(
                ui,
                &mut self.query,
                "Find a tool or task   ·   Ctrl+K",
                w - 68.,
            );
            if self.focus_search {
                response.request_focus();
                self.focus_search = false;
            }
            if self.query.len() > 256 {
                self.query.clone_from(&previous);
                self.shell.notice("Keep the search under 256 bytes.");
            }
            if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                enter = true;
            }
            if pulse_ui::glyph_button(ui, "\u{e711}", "Clear search").clicked() {
                self.query.clear();
                response.request_focus();
            }
        });
        if self.query != previous {
            self.reset_scroll = true;
        }
        let mut matches = tools::catalog()
            .filter(|(group, tool)| {
                (match self.page {
                    0 => true,
                    1 => self.favorites.contains(tool.id),
                    n => n == *group,
                }) && (!self.show_active || self.desks.get(tool.id).is_some_and(Desk::active))
                    && tool.matches(*group, &self.query)
            })
            .collect::<Vec<_>>();
        let query = self.query.trim().to_lowercase();
        if !query.is_empty() {
            matches.sort_by_key(|(_, tool)| {
                let name = tool.name.to_lowercase();
                if name == query {
                    0
                } else if name.starts_with(&query) {
                    1
                } else if name.contains(&query) {
                    2
                } else {
                    3
                }
            });
        }
        if enter && let Some((_, first)) = matches.first() {
            return Some(Action::Activate(first));
        }
        ui.horizontal(|ui| {
            ui.label(small(t, format!("{} tools", matches.len())));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(small(
                    t,
                    "Enter opens the first match   ·   Ctrl+D to favorite a tool",
                ));
            });
        });
        if matches.is_empty() {
            let empty_favorites = self.page == 1 && self.favorites.is_empty();
            let (icon, title, hint) = if empty_favorites {
                (
                    "\u{e734}",
                    "Make this list yours",
                    "Select a star on any tool to keep it here.",
                )
            } else {
                (
                    "\u{e721}",
                    "No tools match",
                    "Try a shorter phrase, or search all categories.",
                )
            };
            pulse_ui::empty(ui, t, icon, title, hint);
            if pulse_ui::primary(ui, t, "Browse all tools").clicked() {
                action = Some(Action::Search);
            }
            return action;
        }
        let mut area = ScrollArea::vertical()
            .id_salt("catalog")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.reset_scroll) {
            area = area.vertical_scroll_offset(0.);
        }
        area.show(ui, |ui| {
            let cols = (ui.available_width() / 300.).floor().clamp(1., 4.) as usize;
            let groups = self.page < 2 && query.is_empty() && !self.show_active;
            for section in matches.chunk_by(|a, b| !groups || a.0 == b.0) {
                if groups {
                    ui.horizontal(|ui| {
                        let group = section[0].0;
                        let accent = t.series[group - 2];
                        ui.label(RichText::new(NAV[group].1).color(accent).font(bold(17.)));
                        ui.label(small(t, section.len().to_string()));
                    });
                }
                for row in section.chunks(cols) {
                    ui.columns(cols, |columns| {
                        for (ui, &(group, tool)) in columns.iter_mut().zip(row) {
                            let favorite = self.favorites.contains(tool.id);
                            let active = self.desks.get(tool.id).is_some_and(Desk::active);
                            if let Some(clicked) = tile(ui, t, group, tool, favorite, active) {
                                action = Some(clicked);
                            }
                        }
                    });
                }
                if groups {
                    ui.add_space(6.);
                }
            }
        });
        action
    }
}

fn tile(
    ui: &mut Ui,
    t: Palette,
    group: usize,
    tool: &'static Tool,
    favorite: bool,
    active: bool,
) -> Option<Action> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 86.), Sense::hover());
    let mut body = rect;
    body.max.x -= 44.;
    let star = Rect::from_min_max(pos2(body.max.x, rect.top()), rect.max);
    let select = ui
        .interact(body, Id::new(("open", tool.id)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tool.help);
    select.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, tool.name));
    let tip = if favorite {
        "Remove from favorites"
    } else {
        "Add to favorites"
    };
    let toggle = ui
        .interact(star, Id::new(("star", tool.id)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip);
    toggle.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::Checkbox,
            true,
            favorite,
            format!("{tip}: {}", tool.name),
        )
    });
    if ui.is_rect_visible(rect) {
        let color = t.series[group - 2];
        let hover = select.hovered() || select.has_focus();
        let draw = ui.painter();
        draw.rect_filled(
            rect,
            pulse_ui::CARD,
            if hover { t.surface } else { t.panel },
        );
        draw.rect_stroke(
            rect,
            pulse_ui::CARD,
            Stroke::new(1_f32, if hover { color } else { t.line }),
            StrokeKind::Inside,
        );
        let icon = Rect::from_min_size(rect.min + vec2(12., 10.), vec2(28., 28.));
        draw.rect_filled(icon, 7, t.panel.lerp_to_gamma(color, 0.14));
        draw.text(
            icon.center(),
            Align2::CENTER_CENTER,
            NAV[group].0,
            symbol(15.),
            color,
        );
        let title = Rect::from_min_max(
            rect.min + vec2(48., 10.),
            pos2(body.right() - 8., icon.bottom()),
        );
        pulse_ui::text(ui, title, tool.name, bold(16.), t.ink, Align::Min);
        if active {
            draw.circle_filled(pos2(body.right() - 2., icon.center().y), 3., t.series[0]);
        }
        let at = pos2(star.center().x, icon.center().y);
        if toggle.hovered() || toggle.has_focus() {
            draw.rect_filled(Rect::from_center_size(at, vec2(32., 32.)), 8, t.hover);
        }
        draw.text(
            at,
            Align2::CENTER_CENTER,
            if favorite { "\u{e735}" } else { "\u{e734}" },
            symbol(16.),
            if favorite { t.warning } else { t.sub },
        );
        let mut job = egui::text::LayoutJob::simple(
            tool.help.into(),
            FontId::proportional(13.),
            t.sub,
            body.width() - 14.,
        );
        job.wrap.max_rows = 2;
        let galley = draw.layout_job(job);
        draw.galley(rect.min + vec2(14., 44.), galley, t.sub);
    }
    if toggle.clicked() {
        Some(Action::Favorite(tool))
    } else if select.clicked() {
        Some(Action::Activate(tool))
    } else {
        None
    }
}
