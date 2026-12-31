use pulse_ui::{
    Palette,
    egui::{
        scroll_area::ScrollSource,
        text::{CCursor, CCursorRange, LayoutJob},
        *,
    },
};
use serde::{Deserialize, Serialize};
use std::ops::Range;

const MAX_CHARS: usize = 2_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
enum Tone {
    #[default]
    Normal,
    Accent,
    Green,
    Orange,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    text: String,
    size: u8,
    tone: Tone,
}

impl Default for Note {
    fn default() -> Self {
        Self {
            text: String::new(),
            size: 18,
            tone: Tone::default(),
        }
    }
}

impl Note {
    pub fn valid(&self) -> bool {
        !self.text.trim().is_empty()
            && self.text.chars().count() <= MAX_CHARS
            && (12..=40).contains(&self.size)
    }

    fn formatted(&self, t: Palette) -> LayoutJob {
        let color = match self.tone {
            Tone::Normal => t.ink,
            Tone::Accent => t.accent,
            Tone::Green => t.series[0],
            Tone::Orange => t.series[3],
        };
        let mut job = LayoutJob::default();
        for (index, line) in self.text.split('\n').enumerate() {
            let heading = line.strip_prefix("# ");
            let size = f32::from(self.size);
            let font_id = if heading.is_some() {
                pulse_ui::bold(size * 1.3)
            } else {
                FontId::proportional(size)
            };
            let base = TextFormat {
                font_id,
                color,
                ..Default::default()
            };
            if index > 0 {
                job.append("\n", 0., base.clone());
            }
            let mut rest = heading.unwrap_or(line);
            if let Some(item) = rest.strip_prefix("- ") {
                job.append("•  ", 0., base.clone());
                rest = item;
            }
            // Only paired markers on this line have meaning; never fetch links or images.
            while let Some((start, end, marker)) = ["**", "_", "`"]
                .into_iter()
                .filter_map(|m| {
                    let start = rest.find(m)?;
                    let inner = start + m.len();
                    let end = inner + rest[inner..].find(m)?;
                    (inner < end).then_some((start, end, m))
                })
                .min_by_key(|&(start, _, _)| start)
            {
                if start > 0 {
                    job.append(&rest[..start], 0., base.clone());
                }
                let mut format = base.clone();
                match marker {
                    "**" => format.font_id = pulse_ui::bold(base.font_id.size),
                    "_" => format.italics = true,
                    _ => {
                        format.font_id = FontId::monospace(size * 0.92);
                        format.background = t.hover;
                    }
                }
                job.append(&rest[start + marker.len()..end], 0., format);
                rest = &rest[end + marker.len()..];
            }
            job.append(rest, 0., base);
        }
        job
    }

    fn wrap(&mut self, selected: Range<usize>, marker: &str) -> Option<Range<usize>> {
        let len = self.text.chars().count();
        let width = marker.chars().count();
        if len + width * 2 > MAX_CHARS || selected.end > len || selected.start > selected.end {
            return None;
        }
        let byte = |index| {
            self.text
                .char_indices()
                .nth(index)
                .map_or(self.text.len(), |(i, _)| i)
        };
        let (start, end) = (byte(selected.start), byte(selected.end));
        self.text.insert_str(end, marker);
        self.text.insert_str(start, marker);
        Some(selected.start + width..selected.end + width)
    }

    pub fn edit(&mut self, ui: &mut Ui, t: Palette) {
        let id = ui.make_persistent_id("note text");
        ui.horizontal_wrapped(|ui| {
            ui.label("Size");
            ui.add(DragValue::new(&mut self.size).range(12..=40).suffix(" pt"));
            for (tone, label) in [
                (Tone::Normal, "Default"),
                (Tone::Accent, "Accent"),
                (Tone::Green, "Green"),
                (Tone::Orange, "Orange"),
            ] {
                ui.selectable_value(&mut self.tone, tone, label);
            }
        });
        let len = self.text.chars().count();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = vec2(8., 4.);
            for (marker, label) in [("**", "Bold"), ("_", "Italic"), ("`", "Code")] {
                if ui
                    .add_enabled(len + 2 * marker.len() <= MAX_CHARS, Button::new(label))
                    .clicked()
                {
                    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                    let selection = state
                        .cursor
                        .char_range()
                        .map_or(len..len, |c| c.as_sorted_char_range());
                    if let Some(inner) = self.wrap(selection, marker) {
                        state.cursor.set_char_range(Some(CCursorRange::two(
                            CCursor::new(inner.start),
                            CCursor::new(inner.end),
                        )));
                        state.store(ui.ctx(), id);
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                }
            }
            ui.label(pulse_ui::small(
                t,
                "Start a line with # for a heading or - for a bullet.",
            ));
        });
        ui.columns(2, |columns| {
            columns[0].label(pulse_ui::small(t, format!("Text  ·  {len} / {MAX_CHARS}")));
            ScrollArea::vertical()
                .id_salt("note input")
                .max_height(146.)
                .show(&mut columns[0], |ui| {
                    ui.add(
                        TextEdit::multiline(&mut self.text)
                            .id(id)
                            .char_limit(MAX_CHARS)
                            .desired_width(f32::INFINITY)
                            .desired_rows(6)
                            .hint_text("Enter a note…"),
                    );
                });
            columns[1].label(pulse_ui::small(t, "Preview"));
            ScrollArea::vertical()
                .id_salt("note preview")
                .max_height(146.)
                .show(&mut columns[1], |ui| {
                    ui.add(Label::new(self.formatted(t)).wrap());
                });
        });
        ui.label(pulse_ui::small(t, "Saved as plain text in the layout. Visible when sharing Mosaic. Ctrl+H hides everything."));
    }

    pub fn show(&self, ui: &mut Ui, t: Palette) {
        ScrollArea::vertical()
            .id_salt("note body")
            .min_scrolled_height(1.)
            .scroll_source(ScrollSource {
                drag: false,
                ..Default::default()
            })
            .show(ui, |ui| {
                ui.add(Label::new(self.formatted(t)).wrap().selectable(false));
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_unicode_is_wrapped_by_character_not_byte_and_displayed_as_rich_text() {
        let mut note = Note {
            text: "🚀 Café\n- _today_ `cmd` and **unfinished".into(),
            ..Note::default()
        };
        assert_eq!(note.wrap(2..6, "**"), Some(4..8));
        let job = note.formatted(Palette::new(false, "Mosaic"));
        assert_eq!(job.text, "🚀 Café\n•  today cmd and **unfinished");
        let style = |portion| {
            &job.sections
                .iter()
                .find(|s| &job.text[s.byte_range.clone()] == portion)
                .unwrap()
                .format
        };
        assert_eq!(style("Café").font_id, pulse_ui::bold(18.));
        assert!(style("today").italics);
        assert_eq!(style("cmd").font_id.family, FontFamily::Monospace);
    }

    #[test]
    fn note_limits_prevent_losing_text_to_formatting() {
        let text = "x".repeat(MAX_CHARS);
        let mut note = Note {
            text: text.clone(),
            ..Note::default()
        };
        assert!(note.wrap(0..1, "_").is_none());
        assert_eq!(note.text, text);
        note.text.push('y');
        assert!(!note.valid());
    }
}
