use crate::{
    desktop::{Desktop, Display},
    native::{self, Windows},
};
use pulse_ui::{self as p, Shell, egui::*};
use std::time::{Duration, Instant};

const LETTERS: &[(&str, &str)] = &[
    ("A", "àáâäãåāăąǎæÀÁÂÄÃÅĀĂĄǍÆ"),
    ("C", "çćĉċčÇĆĈĊČ"),
    ("D", "ďđðĎĐÐ"),
    ("E", "éèêëēĕėęěÉÈÊËĒĔĖĘĚ"),
    ("G H", "ĝğġģĥħĜĞĠĢĤĦ"),
    ("I J", "íìîïĩīĭįıĵÍÌÎÏĨĪĬĮİĴ"),
    ("K L", "ķĺļľŀłĶĹĻĽĿŁ"),
    ("N", "ñńņňÑŃŅŇ"),
    ("O", "óòôöõøōŏőœÓÒÔÖÕØŌŎŐŒ"),
    ("R", "ŕŗřŔŖŘ"),
    ("S", "ßśŝşšŚŜŞŠẞ"),
    ("T", "ţťŧþŢŤŦÞ"),
    ("U", "úùûüũūŭůűųÚÙÛÜŨŪŬŮŰŲ"),
    ("W Y Z", "ŵýÿŷźżžŴÝŸŶŹŻŽ"),
    ("Arrows", "←→↑↓↔↕⇐⇒⇑⇓⇔↖↗↘↙"),
    ("Math", "±×÷≈≠≤≥∞∑√∫µπ∆°‰½¼¾²³"),
    ("Currency", "€£¥¢₹₩₽₿฿₺"),
    ("Punctuation", "‘’“”«»–—…•·¡¿§©®™†‡¶"),
];

const GUIDE: &[(&str, &str, &str)] = &[
    ("Window", "Win + Left / Right", "Snap a window to a side"),
    (
        "Window",
        "Win + Shift + Left / Right",
        "Move to the next monitor",
    ),
    ("Window", "Win + Z", "Open snap layouts on Windows 11"),
    ("Window", "Alt + Tab", "Switch applications"),
    ("Window", "Alt + Space", "Open the window menu"),
    ("Desktop", "Win + Tab", "Open Task View"),
    ("Desktop", "Win + Ctrl + D", "Create a virtual desktop"),
    (
        "Desktop",
        "Win + Ctrl + Left / Right",
        "Switch virtual desktops",
    ),
    ("Desktop", "Win + Ctrl + F4", "Close this desktop"),
    ("Desktop", "Win + D", "Show or restore desktop"),
    ("Desktop", "Win + P", "Choose a projection mode"),
    ("Files", "Win + E", "Open File Explorer"),
    ("Files", "Ctrl + Shift + N", "Create a folder"),
    ("Files", "Alt + Enter", "Show properties"),
    ("Files", "Alt + Up", "Go up a folder"),
    ("Files", "Alt + P", "Toggle the preview pane"),
    ("Files", "F2", "Rename the selection"),
    ("Files", "Ctrl + L", "Edit the address bar"),
    ("Files", "Ctrl + Shift + C", "Copy as path on Windows 11"),
    ("Input", "Win + V", "Show Windows clipboard history"),
    ("Input", "Win + .", "Open symbols and emoji"),
    ("Input", "Win + H", "Open voice typing"),
    ("Input", "Win + Space", "Change keyboard language"),
    ("Screen", "Win + Shift + S", "Take a snip"),
    ("Screen", "Win + Plus", "Open Magnifier"),
    ("Screen", "Win + Esc", "Close Magnifier"),
    ("Screen", "Win + Ctrl + Enter", "Toggle Narrator"),
    ("System", "Win + I", "Open Settings"),
    ("System", "Win + L", "Lock this PC"),
    ("System", "Ctrl + Shift + Esc", "Open Task Manager"),
    ("System", "Win + R", "Open Run"),
    ("Power Toys", "Ctrl + K", "Search all built-in tools"),
    (
        "Power Toys",
        "Ctrl + 1 / 2 / 3 / 4",
        "Board, mixer, text and ruler",
    ),
    ("Power Toys", "Ctrl + B", "Collapse or expand the sidebar"),
];

#[derive(Default)]
pub struct Typing {
    letters: String,
    phrase: String,
    lookup: String,
    recent: Vec<char>,
}

impl Typing {
    pub fn accents(&mut self, ui: &mut Ui, shell: &mut Shell) {
        let t = shell.t;
        p::panel(ui, t, |ui| {
            ui.label(p::small(
                t,
                "Click a character to copy it and append it to your phrase.",
            ));
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut self.phrase)
                        .desired_width((ui.available_width() - 260.).max(180.))
                        .char_limit(4096)
                        .hint_text("Compose a phrase"),
                );
                if p::primary(ui, t, "Copy phrase").clicked() {
                    ui.ctx().copy_text(self.phrase.clone());
                    shell.notice("Phrase copied.");
                }
                if ui.button("Clear").clicked() {
                    self.phrase.clear();
                }
            });
            p::search(
                ui,
                &mut self.letters,
                "Find a base letter or group",
                ui.available_width() - 30.,
            );
        });
        let recent = self.recent.iter().collect::<String>();
        for (label, chars) in
            std::iter::once(("Recent", recent.as_str())).chain(LETTERS.iter().copied())
        {
            if chars.is_empty()
                || !(label.to_lowercase().contains(&self.letters.to_lowercase())
                    || chars.contains(&self.letters))
            {
                continue;
            }
            ui.horizontal_wrapped(|ui| {
                ui.add_sized([105., 32.], Label::new(p::small(t, label)));
                for ch in chars.chars() {
                    if ui
                        .small_button(RichText::new(ch.to_string()).size(19.))
                        .on_hover_text(format!("U+{:04X}", ch as u32))
                        .clicked()
                    {
                        ui.ctx().copy_text(ch.to_string());
                        if self.phrase.len() < 4096 {
                            self.phrase.push(ch);
                        }
                        self.recent.retain(|v| *v != ch);
                        self.recent.insert(0, ch);
                        self.recent.truncate(14);
                        shell.notice(format!("{ch} copied."));
                    }
                }
            });
        }
    }

    pub fn guide(&mut self, ui: &mut Ui, shell: &mut Shell) {
        let t = shell.t;
        p::search(
            ui,
            &mut self.lookup,
            "Search by action, app or key",
            ui.available_width() - 25.,
        );
        let filter = self.lookup.to_lowercase();
        let items = GUIDE
            .iter()
            .filter(|(group, keys, action)| {
                let s = format!("{group} {keys} {action}").to_lowercase();
                filter.split_whitespace().all(|w| s.contains(w))
            })
            .collect::<Vec<_>>();
        ui.horizontal(|ui| {
            p::badge(ui, t, &format!("{} matches", items.len()));
            if ui.button("Copy list").clicked() {
                ui.ctx().copy_text(
                    items
                        .iter()
                        .map(|(group, keys, action)| format!("{group}\t{keys}\t{action}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
        });
        p::panel(ui, t, |ui| {
            for (group, keys, action) in items {
                if p::row(
                    ui,
                    t,
                    &[
                        (keys, 0.39, Align::Min),
                        (action, 0.44, Align::Min),
                        (group, 0.17, Align::Max),
                    ],
                    false,
                    false,
                )
                .on_hover_text(format!("{keys}: {action}"))
                .clicked()
                {
                    ui.ctx().copy_text(keys.to_string());
                    shell.notice("Shortcut copied as text.");
                }
            }
        });
    }
}

fn target(d: Display, x: f32, y: f32) -> (i32, i32) {
    let r = d.work;
    (
        r.x + ((r.w - 1) as f32 * x.clamp(0., 1.)).round() as i32,
        r.y + ((r.h - 1) as f32 * y.clamp(0., 1.)).round() as i32,
    )
}

fn jump(point: (i32, i32)) -> Result<(), String> {
    if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SetCursorPos(point.0, point.1) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

#[derive(Default)]
pub struct Map {
    previous: Option<(i32, i32)>,
}

impl Map {
    pub fn show(&mut self, ui: &mut Ui, shell: &mut Shell, interactive: bool) {
        let t = shell.t;
        let displays = match Windows.displays() {
            Ok(v) => v,
            Err(e) => {
                ui.colored_label(t.warning, e);
                return;
            }
        };
        let cursor = native::cursor().ok();
        ui.label(p::small(
            t,
            if interactive {
                "Click a point on the map to move the pointer. Work areas exclude the taskbar."
            } else {
                "Work areas in desktop pixels, excluding taskbars. The dot tracks your pointer."
            },
        ));
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 245.), Sense::hover());
        ui.painter().rect_filled(rect, 10, t.panel);
        let screen = |d: &Display| {
            Rect::from_min_size(
                pos2(d.work.x as f32, d.work.y as f32),
                vec2(d.work.w as f32, d.work.h as f32),
            )
        };
        let all = displays.iter().map(screen).reduce(Rect::union).unwrap();
        let scale = ((rect.width() - 32.) / all.width()).min((rect.height() - 32.) / all.height());
        let project = |pt: Pos2| rect.center() + (pt - all.center()) * scale;
        let mut to = None;
        for (i, d) in displays.iter().enumerate() {
            let r = screen(d);
            let target_rect = Rect::from_min_max(project(r.min), project(r.max));
            let response = ui.interact(
                target_rect,
                ui.id().with(i),
                if interactive {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            ui.painter().rect_filled(
                target_rect.shrink(1.),
                6,
                if response.hovered() {
                    t.hover
                } else {
                    t.surface
                },
            );
            ui.painter().rect_stroke(
                target_rect.shrink(1.),
                6,
                Stroke::new(1.5_f32, if d.primary { t.accent } else { t.line }),
                StrokeKind::Inside,
            );
            ui.painter().text(
                target_rect.center(),
                Align2::CENTER_CENTER,
                (i + 1).to_string(),
                p::bold(20.),
                t.ink,
            );
            if interactive
                && response.clicked()
                && let Some(pt) = response.interact_pointer_pos()
            {
                let pos = (pt - target_rect.min) / target_rect.size();
                to = Some(target(*d, pos.x, pos.y));
            }
        }
        if let Some((x, y)) = cursor {
            ui.painter()
                .circle_filled(project(pos2(x as f32, y as f32)), 5., t.warning);
            ui.label(format!("Pointer: {x}, {y}"));
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
        let mut lines = vec![];
        for (i, d) in displays.iter().enumerate() {
            let label = format!(
                "Display {}{}   {} px   x {}   y {}",
                i + 1,
                if d.primary { " (primary)" } else { "" },
                d.work.size(),
                d.work.x,
                d.work.y
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(&label);
                if interactive && ui.button("Move to center").clicked() {
                    to = Some(target(*d, 0.5, 0.5));
                }
            });
            lines.push(label);
        }
        if !interactive && ui.button("Copy layout").clicked() {
            ui.ctx().copy_text(lines.join("\n"));
        }
        if let Some(destination) = to {
            match jump(destination) {
                Ok(()) => self.previous = cursor,
                Err(e) => shell.notice(e),
            }
        }
        if interactive
            && let Some(before) = self.previous
            && ui.button("Return to previous point").clicked()
        {
            match jump(before) {
                Ok(()) => self.previous = None,
                Err(e) => shell.notice(e),
            }
        }
    }
}

pub struct Focus {
    work: u32,
    rest: u32,
    rounds: u32,
    step: u32,
    deadline: Option<Instant>,
    paused: Option<Duration>,
}

impl Default for Focus {
    fn default() -> Self {
        Self {
            work: 25,
            rest: 5,
            rounds: 4,
            step: 0,
            deadline: None,
            paused: None,
        }
    }
}

impl Focus {
    fn duration(&self) -> Duration {
        Duration::from_secs(
            60 * u64::from(if self.step % 2 == 0 {
                self.work
            } else {
                self.rest
            }),
        )
    }
    fn next(&mut self, now: Instant) {
        self.step += 1;
        self.paused = None;
        self.deadline = (self.step < 2 * self.rounds - 1).then(|| now + self.duration());
    }
    fn label(&self, remaining: Duration) -> String {
        format!(
            "{} {} of {}   {:02}:{:02}",
            if self.step % 2 == 0 { "Focus" } else { "Break" },
            self.step / 2 + 1,
            self.rounds,
            remaining.as_secs() / 60,
            remaining.as_secs() % 60
        )
    }
    pub fn status(&mut self, ctx: &Context, shell: &mut Shell) -> Option<String> {
        let now = Instant::now();
        if let Some(end) = self.deadline {
            if now >= end {
                self.next(now);
                shell.notice(if self.deadline.is_none() {
                    "Focus session complete."
                } else if self.step % 2 == 0 {
                    "Back to focus."
                } else {
                    "Take a break."
                });
                ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                    UserAttentionType::Informational,
                ));
            }
            ctx.request_repaint_after(Duration::from_millis(400));
        }
        self.deadline
            .map(|d| self.label(d.saturating_duration_since(now)))
            .or_else(|| self.paused.map(|d| format!("Paused: {}", self.label(d))))
    }
    pub fn show(&mut self, ui: &mut Ui, shell: &mut Shell) {
        let now = Instant::now();
        let t = shell.t;
        p::panel(ui, t, |ui| {
            if let Some(time) = self
                .deadline
                .map(|end| end.saturating_duration_since(now))
                .or(self.paused)
            {
                ui.heading(self.label(time));
                p::meter(
                    ui,
                    t,
                    1. - time.as_secs_f32() / self.duration().as_secs_f32(),
                    t.accent,
                );
                ui.horizontal_wrapped(|ui| {
                    if self.deadline.is_some() {
                        if ui.button("Pause").clicked() {
                            self.deadline = None;
                            self.paused = Some(time);
                        }
                    } else if ui.button("Resume").clicked() {
                        self.deadline = Some(now + time);
                        self.paused = None;
                    }
                    if ui.button("Skip period").clicked() {
                        self.next(now);
                    }
                    if ui.button("Stop").clicked() {
                        self.step = 0;
                        self.deadline = None;
                        self.paused = None;
                    }
                });
            } else {
                ui.label(p::section("Schedule"));
                ui.add(Slider::new(&mut self.work, 1..=120).text("Focus minutes"));
                ui.add(Slider::new(&mut self.rest, 1..=30).text("Break minutes"));
                ui.add(Slider::new(&mut self.rounds, 1..=12).text("Focus blocks"));
                ui.label(format!(
                    "{} minutes including breaks",
                    self.work * self.rounds + self.rest * (self.rounds - 1)
                ));
                if p::primary(ui, t, "Start session").clicked() {
                    self.step = 0;
                    self.deadline = Some(now + self.duration());
                    ui.ctx().request_repaint();
                }
            }
        });
        ui.label(p::small(t,"The dashboard shows your timer on every page. Leave it running to receive reminders. Closing it stops the session."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn final_focus_has_no_trailing_break() {
        let mut f = Focus {
            rounds: 2,
            ..Default::default()
        };
        let now = Instant::now();
        f.next(now);
        assert_eq!(f.deadline, Some(now + Duration::from_secs(300)));
        f.next(now);
        f.next(now);
        assert!(f.deadline.is_none());
    }
    #[test]
    fn jump_stays_in_negative_monitor_work_area() {
        let d = Display {
            handle: 0,
            primary: false,
            work: crate::desktop::Bounds {
                x: -1920,
                y: -40,
                w: 1920,
                h: 1040,
            },
        };
        assert_eq!(target(d, 1., 1.), (-1, 999));
        assert_eq!(target(d, 0., 0.), (-1920, -40));
    }
}
