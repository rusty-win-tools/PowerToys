mod clock;
mod note;
mod system;
mod timer;

use crate::{
    board::{Content, Tile},
    geometry::Region,
};
use clock::Clock;
use note::Note;
use pulse_ui::{Palette, egui::*};
use serde::{Deserialize, Serialize};
pub use system::Monitor;
use system::System;
use timer::Countdown;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Widget {
    Countdown(Countdown),
    Clock(Clock),
    System(System),
    Note(Note),
}

impl Widget {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Countdown(_) => "Countdown",
            Self::Clock(_) => "Clock",
            Self::System(_) => "System load",
            Self::Note(_) => "Note",
        }
    }

    pub fn valid(&self) -> bool {
        match self {
            Self::Countdown(timer) => timer.valid(),
            Self::Note(note) => note.valid(),
            Self::Clock(_) | Self::System(_) => true,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, t: Palette, monitor: &mut Monitor) {
        match self {
            Self::Countdown(timer) => timer.show(ui, t),
            Self::Clock(clock) => clock.show(ui, t),
            Self::System(system) => system.show(ui, t, monitor),
            Self::Note(note) => note.show(ui, t),
        }
    }
}

fn readout(ui: &Ui, area: Rect, text: &str, color: Color32) {
    let size = (area.width() / (0.6 * text.chars().count() as f32))
        .min(area.height() * 0.75)
        .clamp(11., 86.);
    pulse_ui::text(ui, area, text, pulse_ui::bold(size), color, Align::Center);
}

#[derive(Default)]
pub struct Settings {
    draft: Option<Widget>,
    label: String,
    pub replace: Option<usize>,
    form_id: Option<Id>,
}

impl Settings {
    pub fn edit(widget: &Widget, label: &str, replace: Option<usize>) -> Self {
        let mut draft = widget.clone();
        if replace.is_none()
            && let Widget::Countdown(timer) = &mut draft
        {
            timer.reset();
        }
        let label = if replace.is_some() {
            label.to_owned()
        } else {
            format!("{} copy", label.chars().take(75).collect::<String>())
        };
        Self {
            draft: Some(draft),
            label,
            replace,
            form_id: None,
        }
    }

    fn choose(&mut self, ui: &mut Ui, t: Palette) {
        ui.label(pulse_ui::section("Add a widget"));
        for (widget, detail) in [
            (
                Widget::Countdown(Countdown::new(300)),
                "Set a duration, start, pause and reset on the dashboard",
            ),
            (
                Widget::Clock(Clock::default()),
                "Local or UTC time, with optional date and seconds",
            ),
            (
                Widget::System(System::default()),
                "Live CPU usage and physical memory on this PC",
            ),
            (
                Widget::Note(Note::default()),
                "Headings, lists and styled text saved with your layout",
            ),
        ] {
            if pulse_ui::item(ui, t, widget.kind(), detail, false).clicked() {
                self.label = widget.kind().into();
                self.draft = Some(widget);
            }
        }
    }

    pub fn show(&mut self, ctx: &Context, t: Palette) -> (bool, Option<Tile>) {
        let mut applied = None;
        // A note's text selection and undo history must not carry into another note.
        let form_id = *self
            .form_id
            .get_or_insert_with(|| Id::new(("widget settings", ctx.cumulative_frame_nr())));
        let modal = Modal::new(form_id)
            .frame(pulse_ui::card(t))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 100.).min(620.));
                ui.spacing_mut().item_spacing.y = 7.;
                let Some(widget) = &mut self.draft else {
                    self.choose(ui, t);
                    return ui.button("Cancel").clicked();
                };
                ui.label(pulse_ui::section(widget.kind()));
                ui.horizontal(|ui| {
                    ui.label("Tile name");
                    ui.add(
                        TextEdit::singleline(&mut self.label)
                            .char_limit(80)
                            .desired_width(f32::INFINITY),
                    );
                });
                ScrollArea::vertical()
                    .id_salt("widget form")
                    .max_height((ctx.content_rect().height() - 212.).max(128.))
                    .show(ui, |ui| match widget {
                        Widget::Countdown(timer) => timer.edit(ui, t),
                        Widget::Clock(clock) => clock.edit(ui),
                        Widget::System(system) => system.edit(ui, t),
                        Widget::Note(note) => note.edit(ui, t),
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    let cancel = ui.button("Cancel").clicked();
                    let valid = !self.label.trim().is_empty() && widget.valid();
                    ui.add_enabled_ui(valid, |ui| {
                        let label = if self.replace.is_some() {
                            "Apply"
                        } else {
                            "Add widget"
                        };
                        if pulse_ui::primary(ui, t, label).clicked() {
                            applied = Some(Tile {
                                content: Content::Widget {
                                    widget: widget.clone(),
                                },
                                label: self.label.trim().into(),
                                place: Region::FULL,
                            });
                        }
                    });
                    cancel
                })
                .inner
            });
        (
            modal.inner || modal.should_close() || applied.is_some(),
            applied,
        )
    }
}
