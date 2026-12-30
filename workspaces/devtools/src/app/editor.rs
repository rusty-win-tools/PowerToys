use super::*;
use pulse_ui::{bold, glyph_button, small, symbol};
use tools::Field;

fn input_id(tool: &Tool, second: bool) -> Id {
    Id::new(("input", tool.id, second))
}
fn option_id(tool: &Tool, index: usize) -> Id {
    Id::new(("option", tool.id, index))
}
fn output_id(tool: &Tool) -> Id {
    Id::new(("output", tool.id))
}

fn forget(ctx: &Context, id: Id) {
    ctx.data_mut(|state| state.remove::<egui::text_edit::TextEditState>(id));
}

pub(super) fn reset_input(ctx: &Context, tool: &Tool, second: bool) {
    forget(ctx, input_id(tool, second));
}

pub(super) fn reset_output(ctx: &Context, tool: &Tool) {
    forget(ctx, output_id(tool));
}

pub(super) fn reset(ctx: &Context, tool: &Tool) {
    for index in 0..tool.fields.len() {
        forget(ctx, option_id(tool, index));
    }
    reset_input(ctx, tool, false);
    reset_input(ctx, tool, true);
    reset_output(ctx, tool);
}

pub(super) fn show(
    ui: &mut Ui,
    t: Palette,
    tool: &'static Tool,
    desk: &mut Desk,
    favorite: bool,
    busy: bool,
) -> Option<Action> {
    let mut action = None;
    ui.horizontal(|ui| {
        if glyph_button(ui, "\u{e72b}", "Back to tools   Esc").clicked() {
            action = Some(Action::Back);
        }
        ui.heading(tool.name);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let star = if favorite { "\u{e735}" } else { "\u{e734}" };
            let color = if favorite { t.warning } else { t.ink };
            if ui
                .button(RichText::new(star).font(symbol(16.)).color(color))
                .on_hover_text("Toggle favorite   Ctrl+D")
                .clicked()
            {
                action = Some(Action::Favorite(tool));
            }
            if glyph_button(ui, "\u{e721}", "Find a tool   Ctrl+K").clicked() {
                action = Some(Action::Search);
            }
        });
    });
    ui.add(Label::new(small(t, tool.help)).wrap());
    let available = ui.available_height();
    ScrollArea::vertical()
        .id_salt(("workspace", tool.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let start = ui.cursor().top();
            if busy {
                ui.disable();
            }
            if !tool.fields.is_empty() {
                pulse_ui::card(t)
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 3.;
                        ui.spacing_mut().interact_size.y = 32.;
                        options(ui, t, tool, desk);
                    });
            }
            ui.horizontal(|ui| {
                let verb = match tool.input {
                    Input::None => "Generate",
                    Input::Optional => "Find",
                    _ => "Run",
                };
                if pulse_ui::primary(ui, t, verb)
                    .on_hover_text("Run with current options   Ctrl+Enter")
                    .clicked()
                {
                    action = Some(Action::Run);
                }
                if tool.input != Input::None
                    && ui
                        .button("Sample")
                        .on_hover_text("Load an example with default options and run it")
                        .clicked()
                {
                    action = Some(Action::Sample);
                }
                if ui
                    .add_enabled(desk.active() || desk.error.is_some(), Button::new("Clear"))
                    .on_hover_text("Remove this tool’s inputs, options and result")
                    .clicked()
                {
                    action = Some(Action::Clear);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if desk.error.is_some() {
                        ui.label(small(t, "Check the message below").color(t.danger));
                    } else if desk.stale {
                        ui.label(small(t, "Previous result · run to refresh").color(t.warning));
                    } else if desk.output.is_some() {
                        ui.label(
                            small(t, format!("Completed · {} ms", desk.elapsed_ms))
                                .color(t.series[0]),
                        );
                    } else {
                        ui.label(small(t, "Ctrl+Enter to run"));
                    }
                });
            });
            if let Some(error) = &desk.error {
                let dismiss = Frame::NONE
                    .fill(t.panel.lerp_to_gamma(t.danger, 0.07))
                    .corner_radius(8)
                    .inner_margin(8)
                    .stroke(Stroke::new(1_f32, t.danger))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_top(|ui| {
                            let clicked = glyph_button(ui, "\u{e711}", "Dismiss error").clicked();
                            ScrollArea::vertical()
                                .max_height(84.)
                                .id_salt("error-scroll")
                                .show(ui, |ui| {
                                    ui.add(Label::new(RichText::new(error).color(t.danger)).wrap());
                                });
                            clicked
                        })
                        .inner
                    })
                    .inner;
                if dismiss {
                    desk.error = None;
                }
            }
            let height = (available - (ui.cursor().top() - start) - 4.).max(214.);
            let count = if tool.input == Input::None { 1 } else { 2 };
            let frame = |_| pulse_ui::card(t).inner_margin(11);
            pulse_ui::framed_row(ui, count, frame, |cols| {
                if count == 2 {
                    input(cols[0], t, tool, desk, height, &mut action);
                }
                output(cols[count - 1], t, tool, desk, height, &mut action);
            });
        });
    action
}

fn options(ui: &mut Ui, t: Palette, tool: &Tool, desk: &mut Desk) {
    let count = tool.fields.len();
    let mut changed = false;
    let mut invalid = false;
    let only_flags = tool.fields.iter().all(|f| matches!(f, Field::Flag(..)));
    ui.columns(count, |columns| {
        for (i, (field, ui)) in tool.fields.iter().zip(columns).enumerate() {
            let arg = &mut desk.request.options[i];
            let id = option_id(tool, i);
            let width = ui.available_width();
            match field {
                Field::Choice(name, choices) => {
                    ui.label(small(t, *name));
                    ComboBox::from_id_salt(id)
                        .width(width)
                        .selected_text(&*arg)
                        .truncate()
                        .show_ui(ui, |ui| {
                            for &choice in *choices {
                                if ui.selectable_label(choice == arg, choice).clicked()
                                    && choice != arg
                                {
                                    *arg = choice.into();
                                    changed = true;
                                }
                            }
                        });
                }
                Field::Value(name, _) => {
                    ui.label(small(t, *name));
                    let previous = arg.clone();
                    let response = ui.add(
                        TextEdit::singleline(arg)
                            .id(id)
                            .desired_width((width - 16.).max(28.))
                            .margin(Margin::symmetric(8, 6))
                            .min_size(vec2(width, 32.)),
                    );
                    if response.changed() {
                        if arg.len() > FIELD_LIMIT {
                            *arg = previous;
                            invalid = true;
                            forget(ui.ctx(), id);
                        } else {
                            changed = true;
                        }
                    }
                }
                Field::Flag(name, _) => {
                    if !only_flags {
                        ui.add_space(18.);
                    }
                    let mut value = arg == "true";
                    if ui.checkbox(&mut value, *name).changed() {
                        *arg = value.to_string();
                        changed = true;
                    }
                }
            }
        }
    });
    if changed {
        desk.edited();
    }
    if invalid {
        desk.error = Some("Option unchanged. Use 2 KiB or less for each setting.".into());
    }
}

fn pane(ui: &mut Ui, height: f32, content: impl FnOnce(&mut Ui, f32)) {
    ui.set_min_height(height - 24.);
    ui.spacing_mut().item_spacing = vec2(6., 6.);
    ui.spacing_mut().interact_size.y = 30.;
    ui.spacing_mut().button_padding = vec2(9., 4.);
    content(ui, height - 94.);
}

fn input(
    ui: &mut Ui,
    t: Palette,
    tool: &'static Tool,
    desk: &mut Desk,
    height: f32,
    action: &mut Option<Action>,
) {
    pane(ui, height, |ui, editor_height| {
        let file_mode = tool.input == Input::TextOrFile;
        ui.horizontal(|ui| {
            if let Some((name, _)) = tool.pair {
                if ui.selectable_label(!desk.second, "Input A").clicked() {
                    desk.second = false;
                    desk.focus = true;
                }
                if ui.selectable_label(desk.second, name).clicked() {
                    desk.second = true;
                    desk.focus = true;
                }
            } else {
                let title = match tool.input {
                    Input::Optional => "Filter",
                    _ => "Input",
                };
                ui.label(RichText::new(title).font(bold(16.)));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let tip = if file_mode {
                    "Read raw bytes · 16 MiB maximum"
                } else {
                    "Load UTF-8 text · 128 KiB maximum"
                };
                if ui
                    .button("Open")
                    .on_hover_text(format!("{tip}   Ctrl+O"))
                    .clicked()
                {
                    *action = Some(Action::Open);
                }
            });
        });
        if let Some(file) = &desk.request.file {
            let drop_file = ui
                .allocate_ui_with_layout(
                    vec2(ui.available_width(), editor_height),
                    Layout::top_down(Align::Center),
                    |ui| {
                        ui.set_min_height(editor_height);
                        ui.add_space(((editor_height - 118.) / 2.).max(0.));
                        ui.label(RichText::new("\u{e8a5}").font(symbol(24.)).color(t.accent));
                        ui.add(Label::new(&file.name).truncate())
                            .on_hover_text(&file.name);
                        ui.label(small(
                            t,
                            format!("{} bytes · loaded in memory", file.data.len()),
                        ));
                        ui.button("Detach file")
                            .on_hover_text("Return to the text input")
                            .clicked()
                    },
                )
                .inner;
            if drop_file {
                desk.request.file = None;
                desk.edited();
                desk.focus = true;
            }
            ui.label(small(t, "File bytes take priority over typed text."));
            return;
        }
        let second = desk.second;
        let id = input_id(tool, second);
        let focus = std::mem::take(&mut desk.focus);
        let value = desk.target(second);
        let old = value.clone();
        let hint = match tool.input {
            Input::Optional => "Type a keyword, or leave blank for the full list.",
            Input::TextOrFile => "Type or paste text, or drop a file to use its raw bytes.",
            _ if second => "Paste the second input, or drop a UTF-8 file here.",
            _ => "Type or paste text, drop a UTF-8 file, or try Sample.",
        };
        let response = ScrollArea::vertical()
            .max_height(editor_height)
            .auto_shrink([false, false])
            .id_salt(("edit", id))
            .show(ui, |ui| {
                let width = ui.available_width();
                ui.add(
                    TextEdit::multiline(value)
                        .id(id)
                        .font(TextStyle::Monospace)
                        .desired_width((width - 20.).max(32.))
                        .min_size(vec2(width, editor_height))
                        .desired_rows(3)
                        .margin(10)
                        .hint_text(hint),
                )
            })
            .inner;
        if focus {
            response.request_focus();
        }
        if response.changed() {
            if value.len() > EDIT_LIMIT {
                *value = old;
                reset_input(ui.ctx(), tool, second);
                desk.error = Some(
                    "Input unchanged. Each editor accepts up to 128 KiB of UTF-8 text.".into(),
                );
            } else {
                desk.edited();
            }
        }
        let len = desk.target(second).len();
        let limit = if file_mode {
            "Files ≤ 16 MiB"
        } else {
            "128 KiB limit"
        };
        ui.label(small(
            t,
            format!("{}  ·  {limit}", pulse_ui::bytes(len as u64)),
        ));
    });
}

const PAGE_SIZE: usize = 24 * 1024;

fn page_text(text: &str, index: usize) -> &str {
    let start = text.floor_char_boundary(text.len().min(index * PAGE_SIZE));
    let end = text.floor_char_boundary(text.len().min((index + 1) * PAGE_SIZE));
    &text[start..end]
}

fn output(
    ui: &mut Ui,
    t: Palette,
    tool: &'static Tool,
    desk: &mut Desk,
    height: f32,
    action: &mut Option<Action>,
) {
    pane(ui, height, |ui, mut editor_height| {
        let result = desk.output.as_deref();
        let show_toggle = match result.and_then(|o| o.preview.as_ref()) {
            Some(Preview::Json(_)) => Some(if desk.preview { "Text" } else { "Tree" }),
            Some(Preview::Qr { .. } | Preview::Placeholder { .. }) => {
                Some(if desk.preview { "SVG" } else { "View" })
            }
            _ => None,
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(if desk.stale { "Previous" } else { "Result" }).font(bold(16.)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(result.is_some(), Button::new("Save"))
                    .on_hover_text("Save full result as a new file   Ctrl+S")
                    .clicked()
                {
                    *action = Some(Action::Save(false));
                }
                if result.is_some_and(|o| o.png.is_some())
                    && ui.button("PNG").on_hover_text("Save a PNG image").clicked()
                {
                    *action = Some(Action::Save(true));
                }
                if ui
                    .add_enabled(desk.copyable, Button::new("Copy"))
                    .on_hover_text("Copy full text result   Ctrl+Shift+C")
                    .clicked()
                {
                    *action = Some(Action::Copy);
                }
                if let Some(title) = show_toggle
                    && ui
                        .button(title)
                        .on_hover_text("Switch preview and source text")
                        .clicked()
                {
                    desk.preview = !desk.preview;
                }
            });
        });
        let Some(out) = result else {
            ui.vertical_centered(|ui| {
                ui.add_space(((editor_height - 78.) / 2.).max(0.));
                ui.label(
                    RichText::new("\u{e73c}")
                        .font(symbol(24.))
                        .color(t.series[1]),
                );
                ui.label(RichText::new("Ready when you are").font(bold(16.)));
                let hint = if tool.input == Input::None {
                    "Adjust the options, then generate."
                } else if tool.pair.is_some() {
                    "Fill both input tabs or try Sample."
                } else {
                    "Run the tool to see the result here."
                };
                ui.label(small(t, hint));
            });
            return;
        };
        if let Some(visual) = &out.preview {
            editor_height -= preview::strip(ui, t, visual);
        }
        let pages = out.text.len().div_ceil(PAGE_SIZE).max(1);
        if desk.preview
            && let Some(visual) = &out.preview
        {
            preview::show(ui, t, visual, editor_height, (tool.id, desk.generation));
        } else {
            let mut shown = page_text(&out.text, desk.page);
            ScrollArea::vertical()
                .max_height(editor_height)
                .auto_shrink([false, false])
                .id_salt(("output", tool.id, desk.generation, desk.page))
                .show(ui, |ui| {
                    let width = ui.available_width();
                    ui.add(
                        TextEdit::multiline(&mut shown)
                            .font(TextStyle::Monospace)
                            .id(output_id(tool))
                            .desired_width((width - 20.).max(32.))
                            .desired_rows(2)
                            .min_size(vec2(width, editor_height))
                            .margin(10)
                            .hint_text("The result is empty."),
                    );
                });
        }
        ui.horizontal(|ui| {
            let summary = format!(
                "{} · {}",
                pulse_ui::bytes(out.size() as u64),
                out.extension.to_ascii_uppercase()
            );
            ui.label(small(t, summary))
                .on_hover_text("Copy and Save use the full result, not just the visible page.");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if (out.binary.is_some() || (desk.copyable && out.text.len() <= EDIT_LIMIT))
                    && ui
                        .small_button("Send…")
                        .on_hover_text("Send to another tool without using the clipboard")
                        .clicked()
                {
                    *action = Some(Action::Send);
                }
                if pages > 1 && !desk.preview {
                    if ui
                        .add_enabled(desk.page + 1 < pages, Button::new("›"))
                        .on_hover_text("Next text page")
                        .clicked()
                    {
                        desk.page += 1;
                        reset_output(ui.ctx(), tool);
                    }
                    ui.label(small(t, format!("{} / {pages}", desk.page + 1)));
                    if ui
                        .add_enabled(desk.page > 0, Button::new("‹"))
                        .on_hover_text("Previous text page")
                        .clicked()
                    {
                        desk.page -= 1;
                        reset_output(ui.ctx(), tool);
                    }
                } else if tool.input != Input::None
                    && out.binary.is_none()
                    && out.text.len() <= EDIT_LIMIT
                    && !out.text.contains('\0')
                    && desk.request.file.is_none()
                    && ui
                        .small_button("Use as input")
                        .on_hover_text("Replace the selected input with this result")
                        .clicked()
                {
                    *action = Some(Action::Use);
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paging_never_splits_or_skips_a_multibyte_character() {
        let input = format!("{}🌲{}", "x".repeat(PAGE_SIZE - 1), "π".repeat(PAGE_SIZE));
        let restored: String = (0..input.len().div_ceil(PAGE_SIZE))
            .map(|i| page_text(&input, i))
            .collect();
        assert_eq!(restored, input);
    }
}
