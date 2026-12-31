use crate::{
    extract, ocr,
    source::{self, Source, Task},
};
use arboard::{Clipboard, SetExtWindows};
use pulse_ui::{
    self as kit, Palette, Shell, eframe,
    egui::{self, *},
    native,
};

const PAGES: [(&str, &str); 4] = [
    ("\u{e8d2}", "Text"),
    ("\u{e80a}", "Table"),
    ("\u{ed14}", "QR codes"),
    ("\u{e897}", "Guide"),
];
const TABLE: usize = 1;
const QR: usize = 2;
const GUIDE: usize = 3;

struct Scan {
    outputs: [String; 3],
    label: String,
    warning: Option<String>,
    codes: usize,
    preview: ColorImage,
}

impl Scan {
    fn read(image: image::RgbaImage, max_texture: usize) -> Self {
        let mut label = format!("{} × {} px", image.width(), image.height());
        let mut warning = None;
        let mut outputs = [String::new(), String::new(), String::new()];
        match ocr::recognize(&image) {
            Ok(result) => {
                label.push_str(&format!(
                    "   /   OCR {}   /   {} words",
                    result.language,
                    result.words.len()
                ));
                outputs[0] = result.text;
                outputs[TABLE] = extract::table(&result.words);
            }
            Err(e) => warning = Some(format!("Text and table unavailable: {e}")),
        }
        let codes = extract::qr(&image);
        outputs[QR] = codes.join("\n\n");
        Self {
            outputs,
            label,
            warning,
            codes: codes.len(),
            preview: source::preview(&image, max_texture.min(1600)),
        }
    }
}

struct Document {
    outputs: [String; 3],
    dirty: [bool; 3],
    label: String,
    warning: Option<String>,
    codes: usize,
    preview: TextureHandle,
}

enum Event {
    Scanned(Scan),
    Copied,
    Saved(usize),
}

enum Action {
    Load(Source),
    Copy,
    Save,
    Clear,
    Close,
}

pub struct Lens {
    shell: Shell,
    hwnd: isize,
    hotkey: Option<native::Hotkey>,
    page: usize,
    doc: Option<Document>,
    grid: bool,
    compare: bool,
    task: Option<Task<Event>>,
    pending: Option<Action>,
    exiting: bool,
}

fn editor_id(page: usize) -> Id {
    Id::new(("output", page))
}

impl Lens {
    pub fn new(cc: &eframe::CreationContext<'_>, shell: Shell) -> Self {
        let hwnd = native::window(cc);
        let hotkey = native::Hotkey::register(
            &cc.egui_ctx,
            hwnd,
            native::MOD_CONTROL | native::MOD_ALT,
            'L' as u32,
        )
        .ok();
        let mut app = Self {
            shell,
            hwnd,
            hotkey,
            page: 0,
            doc: None,
            grid: true,
            compare: false,
            task: None,
            pending: None,
            exiting: false,
        };
        if let Some(path) = std::env::args_os().nth(3) {
            app.execute(&cc.egui_ctx, Action::Load(Source::File(path.into())));
        }
        app
    }

    fn clear(&mut self, ctx: &Context) {
        self.doc = None;
        // A new capture must not be able to undo back into an earlier document.
        for page in 0..3 {
            TextEdit::store_state(ctx, editor_id(page), Default::default());
        }
    }

    fn receive(&mut self, ctx: &Context) {
        let Some(result) = self.task.as_ref().and_then(Task::take) else {
            return;
        };
        self.task = None;
        match result {
            Ok(Some(Event::Scanned(scan))) => {
                self.clear(ctx);
                if self.page == GUIDE {
                    self.page = 0;
                }
                if self.page == 0 && scan.codes != 0 && scan.outputs[0].is_empty() {
                    self.page = QR;
                }
                self.grid = true;
                self.doc = Some(Document {
                    outputs: scan.outputs,
                    dirty: [false; 3],
                    label: scan.label,
                    warning: scan.warning,
                    codes: scan.codes,
                    preview: ctx.load_texture(
                        "Current region",
                        scan.preview,
                        TextureOptions::LINEAR,
                    ),
                });
            }
            Ok(Some(Event::Copied)) => self.shell.notice("Copied to clipboard."),
            Ok(Some(Event::Saved(page))) => {
                if let Some(doc) = &mut self.doc {
                    doc.dirty[page] = false;
                }
                self.shell.notice("Saved to a new file.");
            }
            Ok(None) => {}
            Err(e) => self.shell.notice(format!("{e:#}")),
        }
    }

    fn execute(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::Load(source) => {
                let hwnd = self.hwnd;
                let limit = ctx.input(|i| i.max_texture_side);
                self.task = Some(Task::start(
                    ctx,
                    "Reading text, columns and QR codes…",
                    move || {
                        Ok(source
                            .read(hwnd)?
                            .map(|img| Event::Scanned(Scan::read(img, limit))))
                    },
                ));
            }
            Action::Copy | Action::Save => {
                let page = self.page;
                let Some(value) = self.doc.as_ref().and_then(|d| d.outputs.get(page)) else {
                    return;
                };
                if value.is_empty() {
                    self.shell.notice("There is no output to export.");
                    return;
                }
                let value = value.clone();
                self.task = Some(if matches!(action, Action::Copy) {
                    Task::start(ctx, "Copying…", move || {
                        Clipboard::new()?
                            .set()
                            .exclude_from_monitoring()
                            .text(value)?;
                        Ok(Some(Event::Copied))
                    })
                } else {
                    Task::start(ctx, "Save a new file…", move || {
                        let (name, ext) = match page {
                            TABLE => ("Table.tsv", "tsv"),
                            QR => ("QR codes.txt", "txt"),
                            _ => ("Text.txt", "txt"),
                        };
                        Ok(source::save_new(name, ext, value.as_bytes())?
                            .then_some(Event::Saved(page)))
                    })
                });
            }
            Action::Clear => self.clear(ctx),
            Action::Close => {
                self.exiting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn shortcuts(&mut self, ctx: &Context) -> Option<Action> {
        let capture = self
            .hotkey
            .as_ref()
            .and_then(native::Hotkey::take)
            .is_some();
        if self.task.is_some() || self.pending.is_some() {
            return None;
        }
        if capture {
            return Some(Action::Load(Source::Region));
        }
        if let Some(path) = kit::dropped(ctx).into_iter().next() {
            return Some(Action::Load(Source::File(path)));
        }
        ctx.input_mut(|i| {
            for (page, key) in [Key::Num1, Key::Num2, Key::Num3].into_iter().enumerate() {
                if i.consume_key(Modifiers::CTRL, key) {
                    self.page = page;
                }
            }
            if i.consume_key(Modifiers::NONE, Key::F8) {
                Some(Action::Load(Source::Region))
            } else if i.consume_key(Modifiers::CTRL, Key::O) {
                Some(Action::Load(Source::Browse))
            } else if i.consume_key(Modifiers::CTRL, Key::S) {
                Some(Action::Save)
            } else if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::C) {
                Some(Action::Copy)
            } else {
                None
            }
        })
    }

    fn workspace(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let t = self.shell.t;
        let page = self.page;
        kit::header(ui, PAGES[page].1, |ui| {
            if kit::primary(ui, t, "Capture region")
                .on_hover_text("F8   ·   Drag to capture, Esc to cancel")
                .clicked()
            {
                *action = Some(Action::Load(Source::Region));
            }
            if ui.button("Open image").on_hover_text("Ctrl+O").clicked() {
                *action = Some(Action::Load(Source::Browse));
            }
            if self.doc.is_some() && ui.button("Clear").clicked() {
                *action = Some(Action::Clear);
            }
        });
        if self.hotkey.is_none() {
            ui.colored_label(
                t.warning,
                "Ctrl+Alt+L is in use. Press F8 here or use Capture region.",
            );
        }
        if let Some(task) = &self.task {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(task.label);
            });
        }
        if page == GUIDE {
            guide(ui, t);
            return;
        }
        let Some(doc) = self.doc.as_mut() else {
            start(ui, t, page, self.hotkey.is_some());
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(kit::small(t, &doc.label));
            kit::badge(ui, t, &format!("{} QR", doc.codes));
            if doc.dirty[page] {
                ui.colored_label(t.warning, "Edited");
            }
        });
        if let Some(warning) = &doc.warning {
            ui.colored_label(t.warning, warning);
        }
        kit::panel(ui, t, |ui| {
            let output = &mut doc.outputs[page];
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!output.is_empty(), |ui| {
                    let (copy, save) = if page == TABLE {
                        ("Copy TSV", "Save .tsv")
                    } else {
                        ("Copy all", "Save .txt")
                    };
                    if kit::primary(ui, t, copy)
                        .on_hover_text("Ctrl+Shift+C")
                        .clicked()
                    {
                        *action = Some(Action::Copy);
                    }
                    if ui.button(save).on_hover_text("Ctrl+S").clicked() {
                        *action = Some(Action::Save);
                    }
                });
                if page == TABLE {
                    ui.toggle_value(&mut self.grid, "Grid view")
                        .on_hover_text("Turn off to edit tab-separated text");
                }
                ui.toggle_value(&mut self.compare, "Show source");
            });
            let hint = match page {
                TABLE if self.grid => {
                    "Check inferred columns. Turn off Grid view to correct TSV before export."
                }
                TABLE => {
                    "Tab separates cells. Enter starts a row. Check formulas before pasting into a spreadsheet."
                }
                QR => {
                    "QR data is untrusted text. Codes are separated by a blank line. Links never open automatically."
                }
                _ => "Edit the transcription here. Table and QR results have separate editors.",
            };
            ui.label(kit::small(t, hint));
            let h = (ui.available_height() - 8.).max(100.);
            ui.horizontal_top(|ui| {
                if self.compare {
                    let size = vec2(ui.available_width() * 0.38, h);
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter().rect_filled(rect, kit::RADIUS, t.base);
                    let native = doc.preview.size_vec2();
                    let fit = (rect.shrink(5.).size() / native).min_elem();
                    let bounds = Rect::from_center_size(rect.center(), native * fit);
                    ui.painter().image(
                        doc.preview.id(),
                        bounds,
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                }
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        if page == TABLE && self.grid {
                            grid(ui, output, t);
                        } else {
                            let resp = editor(ui, page, output);
                            if resp.changed() {
                                doc.dirty[page] = true;
                            }
                            resp.context_menu(|ui| {
                                if ui.button("Copy entire result").clicked() {
                                    *action = Some(Action::Copy);
                                    ui.close();
                                }
                                if ui.button("Save as…").clicked() {
                                    *action = Some(Action::Save);
                                    ui.close();
                                }
                            });
                        }
                    },
                );
            });
        });
    }
}

impl eframe::App for Lens {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.receive(ctx);
        let mut action = self.shortcuts(ctx);
        let edited = self.doc.as_ref().is_some_and(|d| d.dirty.contains(&true));
        if !self.exiting
            && ctx.input(|i| i.viewport().close_requested())
            && (edited || self.task.is_some())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.task.is_none() {
                self.pending = Some(Action::Close);
            } else {
                self.shell
                    .notice("Finish the current operation before closing.");
            }
        }
        let hint = if self.hotkey.is_some() {
            "Ctrl+Alt+L   Capture"
        } else {
            "F8   Capture"
        };
        self.shell.nav(ctx, &mut self.page, &PAGES, hint);
        kit::body(self.shell.t).show(ctx, |ui| {
            ui.add_enabled_ui(self.task.is_none(), |ui| self.workspace(ui, &mut action));
        });
        if let Some(action) = action
            && self.pending.is_none()
            && self.task.is_none()
        {
            if matches!(action, Action::Clear) || edited && matches!(action, Action::Load(_)) {
                self.pending = Some(action);
            } else {
                self.execute(ctx, action);
            }
        }
        if self.pending.is_some() {
            let mut discard = false;
            if kit::dialog(ctx, self.shell.t, "Discard this result?", |ui| {
                ui.label("The preview, all three outputs and any unsaved edits will be removed from this session.");
                ui.horizontal(|ui| {
                    discard = ui.button("Discard").clicked();
                    ui.button("Keep result").clicked() || discard
                })
                .inner
            }) && let Some(action) = self.pending.take()
                && discard
            {
                self.execute(ctx, action);
            }
        }
        self.shell.finish(ctx);
    }
}

fn editor(ui: &mut Ui, page: usize, text: &mut String) -> Response {
    let size = ui.available_size();
    let hint = match page {
        TABLE => "No cells found. Try a tighter crop of the table.",
        QR => "No QR code decoded. Include the entire square and its quiet margin.",
        _ => "No text found. Try a sharper or larger selection.",
    };
    ScrollArea::vertical()
        .id_salt(("edit", page))
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            let mut edit = TextEdit::multiline(text)
                .id(editor_id(page))
                .hint_text(hint)
                .desired_rows(1)
                .desired_width(f32::INFINITY)
                .min_size(vec2(0., (size.y - 24.).max(1.)))
                .margin(10.);
            if page == TABLE {
                edit = edit.code_editor();
            }
            ui.add(edit)
        })
        .inner
}

fn grid(ui: &mut Ui, text: &str, t: Palette) {
    if text.is_empty() {
        ui.label("No table detected. Select a more tightly cropped table.");
        return;
    }
    let lines: Vec<_> = text.lines().collect();
    ui.spacing_mut().item_spacing = vec2(3., 3.);
    ScrollArea::both()
        .id_salt("tsv")
        .auto_shrink([false; 2])
        .show_rows(ui, 32., lines.len(), |ui, range| {
            for i in range {
                ui.horizontal(|ui| {
                    for value in lines[i].split('\t') {
                        let (r, response) = ui.allocate_exact_size(vec2(152., 32.), Sense::hover());
                        ui.painter()
                            .rect_filled(r, 3, if i % 2 == 0 { t.surface } else { t.base });
                        kit::text(
                            ui,
                            r.shrink(6.),
                            value,
                            FontId::proportional(15.),
                            t.ink,
                            Align::Min,
                        );
                        response.on_hover_text(value);
                    }
                });
            }
        });
}

fn start(ui: &mut Ui, t: Palette, page: usize, hotkey: bool) {
    let (title, hint) = match page {
        TABLE => (
            "Turn columns into cells",
            "Select an aligned table with space between columns. Check the grid and edit the TSV.",
        ),
        QR => (
            "Read QR codes without opening them",
            "Include the whole code and a little margin. Copy or save the decoded payload as text.",
        ),
        _ => (
            "Select a region to read",
            "Drag over text on any display. Release to extract, or press Esc to cancel.",
        ),
    };
    kit::panel(ui, t, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(28.);
            let (r, _) = ui.allocate_exact_size(vec2(84., 72.), Sense::hover());
            let p = ui.painter();
            p.rect_filled(r, kit::CARD, t.hover);
            p.rect_stroke(
                r.shrink(12.),
                6,
                Stroke::new(2_f32, t.accent),
                StrokeKind::Inside,
            );
            for (i, width) in [36., 28., 34.].into_iter().enumerate() {
                p.rect_filled(
                    Rect::from_min_size(r.min + vec2(24., 24. + i as f32 * 10.), vec2(width, 4.)),
                    2,
                    t.accent,
                );
            }
            ui.add_space(6.);
            ui.label(kit::section(title));
            ui.label(hint);
            kit::badge(
                ui,
                t,
                if hotkey {
                    "Ctrl+Alt+L   /   Capture from anywhere"
                } else {
                    "F8   /   Capture here"
                },
            );
            ui.label(kit::small(
                t,
                "Or drop a PNG, JPEG, BMP or WebP image here.",
            ));
            ui.add_space(26.);
        });
    });
    kit::panel(ui, t, |ui| {
        ui.label(kit::section("One capture, three views"));
        ui.label(kit::small(t, "Text, Table and QR codes run locally. No capture history or automatic clipboard writes."));
    });
}

fn guide(ui: &mut Ui, t: Palette) {
    ScrollArea::vertical().show(ui, |ui| {
        kit::panel(ui, t, |ui| {
            ui.label(kit::section("Shortcuts"));
            for (keys, action) in [
                ("Ctrl+Alt+L / F8", "Capture globally / while focused"),
                ("Esc / right-click", "Cancel the screen picker"),
                ("Ctrl+O", "Open an image"),
                ("Ctrl+1 / 2 / 3", "Text / Table / QR codes"),
                ("Ctrl+Shift+C", "Copy the current result"),
                ("Ctrl+S", "Save the current result as a new file"),
                ("Ctrl+B", "Toggle sidebar"),
            ] {
                kit::property(ui, t, keys, action);
            }
        });
        kit::panel(ui, t, |ui| {
            ui.label(kit::section("Review before using"));
            ui.label("Windows OCR uses a recognizer installed for your profile. Install the relevant OCR language in Windows Settings if needed. Small, rotated, handwritten or low-contrast text can be missed.");
            ui.label("Use a tight crop for tables. Gaps between word boxes are estimates; merged cells and prose may need correction. Uncheck Grid view to edit tab-separated rows.");
            ui.label("QR decoding works independently of OCR. Treat text, links and spreadsheet formulas as untrusted. Binary QR payloads are shown in hexadecimal.");
        });
        kit::panel(ui, t, |ui| {
            ui.label(kit::section("Privacy"));
            ui.label("Processing stays on this device. Clear removes the preview and results. Lens keeps no history. Files and clipboard content you export are outside the app.");
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an installed Windows OCR language using Latin digits"]
    fn real_ocr_builds_editable_text_and_tsv_independently_of_preview_size() {
        let scan = Scan::read(crate::capture::tests::sample(), 250);
        assert!(scan.warning.is_none(), "{:?}", scan.warning);
        assert!(scan.outputs[0].contains("3456"));
        let tsv: Vec<_> = scan.outputs[TABLE]
            .lines()
            .map(|row| row.split('\t').collect::<Vec<_>>())
            .collect();
        assert_eq!(tsv.len(), 2, "{tsv:?}");
        assert!(tsv.iter().all(|row| row.len() == 2), "{tsv:?}");
        assert!(tsv[0][0].contains("3456") && tsv[0][1].contains("3456"));
        assert!(tsv[1][0].contains("3456") && tsv[1][1].contains("7890"));
    }
}
