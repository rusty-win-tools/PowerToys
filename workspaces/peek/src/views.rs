use crate::{Content, Document, Peek, formats::Table, media};
use pulse_ui::{self as p, egui::*, native};
use std::time::SystemTime;

fn filter_rows(
    rows: &mut Vec<usize>,
    count: usize,
    previous: &str,
    search: &str,
    find: impl Fn(usize, &mut p::TextFilter) -> bool,
) {
    let mut matcher = p::TextFilter::new(search);
    if !previous.is_empty() && search.is_ascii() && search.starts_with(previous) {
        rows.retain(|&i| find(i, &mut matcher));
    } else {
        rows.clear();
        if !search.is_empty() {
            rows.extend((0..count).filter(|&i| find(i, &mut matcher)));
        }
    }
}

fn date(value: Option<SystemTime>) -> String {
    value
        .map(|v| {
            chrono::DateTime::<chrono::Local>::from(v)
                .format("%d %b %Y, %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "Unknown".into())
}
impl Peek {
    pub fn help(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ScrollArea::vertical().show(ui,|ui|{
            p::empty(ui,t,"\u{e8b7}","Drop files or folders here","Preview locally without opening the original application. Use Ctrl+O to choose multiple files.");
            p::card_row(ui, t, 2,|cols|{
                cols[0].scope(|ui|{
                    ui.label(p::section("From File Explorer"));
                    ui.label(if self.hotkey.is_some(){"Select files in Explorer and press Ctrl+Alt+Space."}else{"Ctrl+Alt+Space is busy. Drop files or choose Open files."});
                    p::property(ui,t,"Left / Right","Previous / next file");
                    p::property(ui,t,"PgUp / PgDn","PDF pages");
                    p::property(ui,t,"Ctrl+F","Filter rows or lines");
                    p::property(ui,t,"Esc","Minimize preview");
                });
                cols[1].scope(|ui|{
                    ui.label(p::section("Preview formats"));
                    for line in ["Images, SVG and PDF pages","Audio and video with Windows codecs","Office text, sheets and slides","CSV, TSV, JSON, source code and logs","ZIP, EPUB, JAR and folder contents","Hex view for any file"]{
                        ui.label(p::small(t,line));
                    }
                });
            });
        });
    }
    pub fn queue(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let mut select = None;
        ScrollArea::vertical().show_rows(ui, 62., self.paths.len(), |ui, range| {
            for i in range {
                let path = &self.paths[i];
                let r = p::item(
                    ui,
                    t,
                    &path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy(),
                    &path.display().to_string(),
                    self.index == i,
                );
                if r.clicked() {
                    select = Some(i);
                }
                r.context_menu(|ui| {
                    if ui.button("Preview").clicked() {
                        select = Some(i);
                        ui.close();
                    }
                    if ui.button("Show in Explorer").clicked() {
                        if let Err(e) = native::reveal(path) {
                            self.shell.notice(e.to_string());
                        }
                        ui.close();
                    }
                });
            }
        });
        if let Some(index) = select {
            self.choose(index);
        }
    }
    pub fn details(&mut self, ui: &mut Ui, doc: &Document) {
        let t = self.shell.t;
        ScrollArea::vertical().show(ui, |ui| {
            p::panel(ui, t, |ui| {
                ui.label(p::section("File information"));
                ui.add(
                    Label::new(doc.path.display().to_string())
                        .wrap()
                        .selectable(true),
                );
                p::property(ui, t, "Preview", &doc.summary);
                p::property(
                    ui,
                    t,
                    "Length",
                    &format!("{}   /   {} bytes", p::bytes(doc.bytes), doc.bytes),
                );
                p::property(ui, t, "Modified", &date(doc.modified));
                p::property(ui, t, "Created", &date(doc.created));
                p::property(
                    ui,
                    t,
                    "Read-only attribute",
                    if doc.readonly { "Yes" } else { "No" },
                );
                if ui.button("Show in Explorer").clicked()
                    && let Err(e) = native::reveal(&doc.path)
                {
                    self.shell.notice(e.to_string());
                }
            });
        });
    }
    fn picture(&mut self, ui: &mut Ui, doc: &Document) {
        ui.horizontal_wrapped(|ui| {
            if doc.pages > 1 {
                if (ui
                    .add_enabled(doc.page > 0, Button::new("Previous"))
                    .clicked()
                    || ui.input(|i| i.key_pressed(Key::PageUp)))
                    && doc.page > 0
                {
                    self.load(Some(doc.page - 1));
                }
                let mut number = doc.page + 1;
                if ui
                    .add(
                        DragValue::new(&mut number)
                            .range(1..=doc.pages)
                            .prefix("Page "),
                    )
                    .changed()
                {
                    self.load(Some(number - 1));
                }
                if (ui
                    .add_enabled(doc.page + 1 < doc.pages, Button::new("Next page"))
                    .clicked()
                    || ui.input(|i| i.key_pressed(Key::PageDown)))
                    && doc.page + 1 < doc.pages
                {
                    self.load(Some(doc.page + 1));
                }
                ui.separator();
            }
            ui.selectable_value(&mut self.zoom, 0., "Fit");
            ui.selectable_value(&mut self.zoom, 1., "100%");
            if ui.button("-").clicked() {
                self.zoom = (if self.zoom == 0. {
                    0.75
                } else {
                    self.zoom / 1.25
                })
                .max(0.05);
            }
            if ui.button("+").clicked() {
                self.zoom = (if self.zoom == 0. {
                    1.25
                } else {
                    self.zoom * 1.25
                })
                .min(8.);
            }
            if self.zoom > 0. {
                ui.label(format!("{:.0}%", self.zoom * 100.));
            }
        });
        let Some(texture) = &self.texture else { return };
        let size = texture.size_vec2() / ui.ctx().pixels_per_point();
        let available = ui.available_size().max(vec2(32., 32.));
        let fit = (available.x / size.x).min(available.y / size.y);
        let dimensions = size
            * if self.zoom == 0. {
                fit.min(1.5)
            } else {
                self.zoom
            };
        ScrollArea::both()
            .id_salt(("image", self.serial))
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                let (area, _) = ui.allocate_exact_size(available.max(dimensions), Sense::hover());
                ui.put(
                    Rect::from_center_size(area.center(), dimensions),
                    Image::new(texture).fit_to_exact_size(dimensions),
                );
            });
    }
    fn filter(
        &mut self,
        ui: &mut Ui,
        count: usize,
        find: impl Fn(usize, &mut p::TextFilter) -> bool,
    ) {
        p::filter_bar(
            ui,
            self.shell.t,
            &mut self.search,
            "Filter lines or rows   Ctrl+F",
            &format!(
                "{} shown",
                if self.applied.is_empty() {
                    count
                } else {
                    self.filtered.len()
                }
            ),
        );
        if self.search != self.applied {
            filter_rows(&mut self.filtered, count, &self.applied, &self.search, find);
            self.applied.clone_from(&self.search);
            ui.ctx().request_repaint();
        }
    }
    fn rows(&self, count: usize) -> usize {
        if self.applied.is_empty() {
            count
        } else {
            self.filtered.len()
        }
    }
    fn actual(&self, index: usize) -> usize {
        if self.applied.is_empty() {
            index
        } else {
            self.filtered[index]
        }
    }
    fn table(&mut self, ui: &mut Ui, table: &Table) {
        self.filter(ui, table.rows.len(), |i, q| {
            table.rows[i].iter().any(|s| q.matches(s))
        });
        let t = self.shell.t;
        let mut next = None;
        let cols = table.columns.len().max(1);
        let width = ui.available_width().max(cols as f32 * 148.);
        let cell = |i: usize| {
            if cols == 3 && (table.columns[0] == "Entry" || !table.paths.is_empty()) {
                if i == 0 { 0.6 } else { 0.2 }
            } else {
                1. / cols as f32
            }
        };
        ScrollArea::horizontal()
            .id_salt(("table", self.serial))
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = p::UNIT;
                let header: Vec<_> = table
                    .columns
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (s.as_str(), cell(i), Align::Min))
                    .collect();
                p::row(ui, t, &header, true, false);
                ScrollArea::vertical()
                    .id_salt(("body", self.serial, &self.applied))
                    .show_rows(ui, p::ROW, self.rows(table.rows.len()), |ui, range| {
                        for idx in range {
                            let index = self.actual(idx);
                            let row = &table.rows[index];
                            let cells: Vec<_> = row
                                .iter()
                                .enumerate()
                                .map(|(i, s)| (s.as_str(), cell(i), Align::Min))
                                .collect();
                            let response = p::row(ui, t, &cells, false, false);
                            if response.clicked()
                                && let Some(path) = table.paths.get(index)
                            {
                                next = Some(path.clone());
                            }
                            response.on_hover_ui(|ui| {
                                ui.set_max_width(520.);
                                ui.add(Label::new(row.join("   |   ")).wrap());
                            });
                        }
                    });
            });
        if let Some(path) = next {
            if let Some(i) = self.paths.iter().position(|v| v == &path) {
                self.choose(i);
            } else {
                if self.paths.len() == 256 {
                    self.paths.remove(0);
                }
                self.paths.push(path);
                self.choose(self.paths.len() - 1);
            }
        }
    }
    pub fn preview(&mut self, ui: &mut Ui, doc: &Document) {
        let t = self.shell.t;
        ui.horizontal_wrapped(|ui| {
            ui.label(p::small(t, &doc.summary));
            if doc.bytes != 0 {
                ui.label(p::small(t, p::bytes(doc.bytes)));
            }
            if doc.shortened {
                p::badge(ui, t, "Partial preview");
            }
        });
        match &doc.body {
            Content::Image(_) => self.picture(ui, doc),
            Content::Table(table) => self.table(ui, table),
            Content::Text(lines) => {
                self.filter(ui, lines.len(), |i, q| q.matches(&lines[i]));
                if self.rows(lines.len()) == 0 {
                    ui.label(p::small(
                        t,
                        if lines.is_empty() {
                            "Empty file"
                        } else {
                            "No matching lines"
                        },
                    ));
                    return;
                }
                p::panel(ui, t, |ui| {
                    ui.spacing_mut().item_spacing.y = p::UNIT;
                    ui.spacing_mut().interact_size.y = 22.;
                    ScrollArea::both()
                        .id_salt(("text", self.serial, &self.applied))
                        .auto_shrink([false; 2])
                        .show_rows(ui, 22., self.rows(lines.len()), |ui, range| {
                            for i in range {
                                let index = self.actual(i);
                                ui.horizontal(|ui| {
                                    ui.set_min_height(22.);
                                    ui.add_sized(
                                        [55., 22.],
                                        Label::new(p::small(t, format!("{:>5}", index + 1))),
                                    );
                                    ui.add(
                                        Label::new(RichText::new(&lines[index]).monospace())
                                            .extend()
                                            .selectable(true),
                                    );
                                });
                            }
                        });
                });
            }
            Content::Media => {
                let result = (|| -> anyhow::Result<()> {
                    if self.player.is_none() {
                        self.player = Some(media::Player::new(ui.ctx(), self.hwnd, &doc.path)?);
                    }
                    self.player.as_mut().unwrap().draw(ui, t)
                })();
                if let Err(e) = result {
                    self.player = None;
                    self.error = Some(e.to_string());
                    ui.ctx().request_repaint();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrowing_and_replacing_a_filter_preserves_original_row_numbers() {
        let lines = ["log 1", "info", "LOG 12", "CAF\u{c9}"];
        let mut matches = Vec::new();
        let mut previous = "";
        for (query, expected) in [
            ("LO", &[0, 2][..]),
            ("LOg 12", &[2]),
            ("LOg", &[0, 2]),
            ("caf\u{e9}", &[3]),
            ("", &[]),
        ] {
            filter_rows(&mut matches, lines.len(), previous, query, |i, q| {
                q.matches(lines[i])
            });
            assert_eq!(matches, expected);
            previous = query;
        }
    }
}
