use pulse_ui::{Shell, egui::*};
use std::collections::HashSet;

const LIMIT: usize = 32 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Case {
    #[default]
    Keep,
    Upper,
    Lower,
    Title,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Space {
    #[default]
    Keep,
    Trim,
    Collapse,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Order {
    #[default]
    Keep,
    Ascending,
    Descending,
    Reverse,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Recipe {
    case: Case,
    spaces: Space,
    order: Order,
    skip_blank: bool,
    unique: bool,
    ignore_case: bool,
}

fn title_case(line: &str) -> String {
    let mut start = true;
    let mut out = String::new();
    for ch in line.to_lowercase().chars() {
        if start && ch.is_alphabetic() {
            out.extend(ch.to_uppercase());
        } else {
            out.push(ch);
        }
        if !matches!(ch, '\'' | '’') {
            start = !ch.is_alphanumeric();
        }
    }
    out
}

impl Recipe {
    fn apply(self, input: &str) -> String {
        let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
        let mut seen = HashSet::new();
        let mut lines = Vec::new();
        for line in normalized.split_terminator('\n') {
            if self.skip_blank && line.trim().is_empty() {
                continue;
            }
            let line = match self.spaces {
                Space::Keep => line.to_owned(),
                Space::Trim => line.trim().to_owned(),
                Space::Collapse => line.split_whitespace().collect::<Vec<_>>().join(" "),
            };
            let line = match self.case {
                Case::Keep => line,
                Case::Upper => line.to_uppercase(),
                Case::Lower => line.to_lowercase(),
                Case::Title => title_case(&line),
            };
            let key = if self.ignore_case {
                line.to_lowercase()
            } else {
                line.clone()
            };
            if !self.unique || seen.insert(key.clone()) {
                lines.push((key, line));
            }
        }
        match self.order {
            Order::Keep => {}
            Order::Ascending => lines.sort_by(|a, b| a.0.cmp(&b.0)),
            Order::Descending => lines.sort_by(|a, b| b.0.cmp(&a.0)),
            Order::Reverse => lines.reverse(),
        }
        let mut result = lines
            .iter()
            .map(|(_, line)| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if !lines.is_empty() && normalized.ends_with('\n') {
            result.push('\n');
        }
        result
    }
}

#[derive(Default)]
pub struct Bench {
    recipe: Recipe,
    input: String,
    preview: String,
    backup: Option<(String, Recipe)>,
    crlf: bool,
}

impl Bench {
    fn replace(&mut self, value: String) -> Result<(), &'static str> {
        if value.len() > LIMIT {
            return Err("Input limit: 32 KiB. Edit refused; use a smaller selection.");
        }
        self.input = value;
        self.preview = self.recipe.apply(&self.input);
        Ok(())
    }

    fn use_result(&mut self) -> Result<(), &'static str> {
        if self.preview.len() > LIMIT {
            return Err("The result exceeds 32 KiB. Use Copy result instead.");
        }
        self.backup = Some((
            std::mem::replace(&mut self.input, self.preview.clone()),
            std::mem::take(&mut self.recipe),
        ));
        Ok(())
    }

    fn restore(&mut self) {
        if let Some((source, recipe)) = self.backup.take() {
            self.recipe = recipe;
            self.input = source;
            self.preview = self.recipe.apply(&self.input);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, shell: &mut Shell, focus: bool) {
        let t = shell.t;
        let id = Id::new("source");
        let mut copy = ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter));
        let before = self.recipe;
        pulse_ui::header(ui, "Text bench", |ui| {
            if pulse_ui::primary(ui, t, "Copy result")
                .on_hover_text("Ctrl+Enter")
                .clicked()
            {
                copy = true;
            }
            if ui.button("Reset steps").clicked() {
                self.recipe = Recipe::default();
            }
        });
        pulse_ui::panel(ui, t, |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            ui.columns(3, |cols| {
                choice(
                    &mut cols[0],
                    "Case",
                    &mut self.recipe.case,
                    &[
                        (Case::Keep, "Keep case"),
                        (Case::Upper, "UPPERCASE"),
                        (Case::Lower, "lowercase"),
                        (Case::Title, "Title Case"),
                    ],
                );
                choice(
                    &mut cols[1],
                    "Whitespace",
                    &mut self.recipe.spaces,
                    &[
                        (Space::Keep, "Keep spacing"),
                        (Space::Trim, "Trim each line"),
                        (Space::Collapse, "Single spaces"),
                    ],
                );
                choice(
                    &mut cols[2],
                    "Order",
                    &mut self.recipe.order,
                    &[
                        (Order::Keep, "Keep order"),
                        (Order::Ascending, "Sort A → Z"),
                        (Order::Descending, "Sort Z → A"),
                        (Order::Reverse, "Reverse lines"),
                    ],
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.recipe.skip_blank, "Skip blanks");
                ui.checkbox(&mut self.recipe.unique, "Unique lines");
                let compare = self.recipe.unique
                    || matches!(self.recipe.order, Order::Ascending | Order::Descending);
                ui.add_enabled(
                    compare,
                    Checkbox::new(&mut self.recipe.ignore_case, "Ignore case"),
                )
                .on_hover_text("For sorting and matching duplicate lines");
                ui.checkbox(&mut self.crlf, "Copy CRLF")
                    .on_hover_text("Otherwise copy with LF line breaks");
            });
        });
        if before != self.recipe {
            self.preview = self.recipe.apply(&self.input);
        }
        let height = (ui.ctx().content_rect().height() - 370.).max(132.);
        pulse_ui::card_row(ui, t, 2, |cols| {
            cols[0].scope(|ui| {
                ui.label(pulse_ui::section("Source"));
                // Reject whole oversized pastes before TextEdit can replace the selection.
                ui.input_mut(|i| {
                    i.events.retain(|event| {
                        let too_long =
                            matches!(event, Event::Paste(s) | Event::Text(s) if s.len() > LIMIT);
                        if too_long {
                            shell.notice("Paste refused. Use at most 32 KiB of plain text.");
                        }
                        !too_long
                    });
                });
                ScrollArea::vertical()
                    .id_salt("source-scroll")
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut draft = self.input.clone();
                        let edit = ui.add(
                            TextEdit::multiline(&mut draft)
                                .id(id)
                                .desired_width(f32::INFINITY)
                                .min_size(vec2(0., height))
                                .font(TextStyle::Monospace)
                                .hint_text("Type or paste here   ·   Ctrl+V"),
                        );
                        if focus {
                            edit.request_focus();
                        }
                        if edit.changed()
                            && let Err(e) = self.replace(draft)
                        {
                            shell.notice(e);
                        }
                    });
                ui.label(pulse_ui::small(t, stats(&self.input)));
            });
            cols[1].scope(|ui| {
                ui.label(pulse_ui::section("Live result"));
                ScrollArea::vertical().id_salt("result-scroll").max_height(height).auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.preview.is_empty() {
                            ui.label(pulse_ui::small(t, if self.input.is_empty() {
                                "Your text stays in memory. Preview your changes here before copying."
                            } else {
                                "Result is empty. Change your steps or reset them."
                            }));
                        } else {
                            ui.add(Label::new(RichText::new(&self.preview).monospace()).wrap().selectable(true));
                        }
                    });
                ui.label(pulse_ui::small(t, stats(&self.preview)));
            });
        });
        if copy {
            if self.preview.is_empty() {
                shell.notice("Nothing to copy. Clipboard unchanged.");
            } else {
                let output = if self.crlf {
                    self.preview.replace('\n', "\r\n")
                } else {
                    self.preview.clone()
                };
                ui.ctx().copy_text(output);
                shell.notice("Result copied.");
            }
        }
        ui.horizontal_wrapped(|ui| {
            let changed = self.input != self.preview && !self.preview.is_empty();
            if ui
                .add_enabled(changed, Button::new("Use result as source"))
                .clicked()
                && let Err(e) = self.use_result()
            {
                shell.notice(e);
            }
            if ui
                .add_enabled(!self.input.is_empty(), Button::new("Clear"))
                .clicked()
            {
                self.backup = Some((std::mem::take(&mut self.input), self.recipe));
                self.preview.clear();
            }
            if ui
                .add_enabled(self.backup.is_some(), Button::new("Undo replacement"))
                .clicked()
            {
                self.restore();
            }
            ui.label(pulse_ui::small(t, "32 KiB input · Ctrl+Enter copies"));
        });
    }
}

fn choice<T: Copy + PartialEq>(ui: &mut Ui, name: &str, value: &mut T, choices: &[(T, &str)]) {
    let label = choices
        .iter()
        .find(|(key, _)| key == value)
        .map_or(name, |(_, text)| text);
    ComboBox::from_id_salt(name)
        .width(ui.available_width())
        .selected_text(label)
        .truncate()
        .show_ui(ui, |ui| {
            for &(key, caption) in choices {
                ui.selectable_value(value, key, caption);
            }
        });
}

fn stats(value: &str) -> String {
    format!(
        "{} lines   ·   {} chars   ·   {}",
        value.lines().count(),
        value.chars().count(),
        pulse_ui::bytes(value.len() as u64)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_precedes_stable_matching_and_sorting() {
        let recipe = Recipe {
            spaces: Space::Collapse,
            skip_blank: true,
            unique: true,
            ignore_case: true,
            order: Order::Ascending,
            ..Default::default()
        };
        assert_eq!(
            recipe.apply("  Zebra\r\napple\t  pie \r\n\r\nzebra\nApple pie\n"),
            "apple pie\nZebra\n"
        );
    }

    #[test]
    fn unicode_case_and_terminal_newlines_survive_pipelines() {
        let mut recipe = Recipe {
            case: Case::Title,
            ..Default::default()
        };
        assert_eq!(
            recipe.apply("DON'T stop—élise!\r\n\r\n"),
            "Don't Stop—Élise!\n\n"
        );
        recipe.case = Case::Upper;
        recipe.order = Order::Reverse;
        assert_eq!(recipe.apply("straße\n東京"), "東京\nSTRASSE");
        recipe.skip_blank = true;
        assert_eq!(recipe.apply("\n\t\n"), "");
    }

    #[test]
    fn replacement_is_undoable_and_oversized_edits_leave_source_intact() {
        let mut bench = Bench::default();
        bench.recipe.order = Order::Reverse;
        bench.replace("one\ntwo".into()).unwrap();
        bench.use_result().unwrap();
        assert_eq!(bench.input, "two\none");
        assert_eq!(bench.preview, bench.input);
        bench.restore();
        assert!(bench.replace("é".repeat(LIMIT)).is_err());
        assert_eq!(bench.input, "one\ntwo");
        assert_eq!(bench.preview, "two\none");
    }
}
