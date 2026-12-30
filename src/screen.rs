use crate::{color::Mixer, native};
use pulse_ui::{Palette, Shell, egui::*};
use std::time::{Duration, Instant};

type Point = (i32, i32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Pixel,
    Mark(usize),
}

struct Timer {
    target: Target,
    due: Instant,
}

impl Timer {
    fn poll(&self, now: Instant) -> Option<Result<Target, String>> {
        let late = now.checked_duration_since(self.due)?;
        // A minimized or suspended app must never sample an unrelated pixel on resume.
        Some(if late >= Duration::from_secs(1) {
            Err("Timer expired while inactive. Try again with the toolbox visible.".into())
        } else {
            Ok(self.target)
        })
    }
}

pub struct Screen {
    mixer: Mixer,
    marks: [Option<Point>; 2],
    timer: Option<Timer>,
}

impl Screen {
    pub fn new(t: Palette) -> Self {
        Self {
            mixer: Mixer::new([t.accent.r(), t.accent.g(), t.accent.b()]),
            marks: [None; 2],
            timer: None,
        }
    }

    pub fn cancel(&mut self) {
        self.timer = None;
    }

    fn capture(&mut self, target: Target) -> Result<String, String> {
        match target {
            Target::Pixel => {
                self.mixer.set(native::pixel()?);
                Ok("Sampled one pixel.".into())
            }
            Target::Mark(i) => {
                self.marks[i] = Some(native::cursor()?);
                Ok(format!("Marked point {}.", ["A", "B"][i]))
            }
        }
    }

    fn arm(&mut self, ui: &mut Ui, t: Palette, target: Target, label: &str) {
        if pulse_ui::primary(ui, t, label).clicked() {
            self.timer = Some(Timer {
                target,
                due: Instant::now() + Duration::from_secs(3),
            });
            ui.ctx().request_repaint();
        }
    }

    pub fn show(&mut self, ui: &mut Ui, shell: &mut Shell, pixel: bool) {
        let t = shell.t;
        let title = if pixel { "Pixel mixer" } else { "Point ruler" };
        pulse_ui::header(ui, title, |ui| {
            if let Some(timer) = &self.timer {
                let remaining = timer.due.saturating_duration_since(Instant::now());
                let what = match timer.target {
                    Target::Pixel => "Pixel",
                    Target::Mark(0) => "Point A",
                    Target::Mark(_) => "Point B",
                };
                if ui.button("Cancel   Esc").clicked()
                    || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
                {
                    self.cancel();
                }
                pulse_ui::badge(
                    ui,
                    t,
                    &format!("{what} in {:.1} s", remaining.as_secs_f32()),
                );
                ui.ctx().request_repaint_after(Duration::from_millis(50));
            } else if pixel {
                self.arm(ui, t, Target::Pixel, "Pick in 3 s");
            } else {
                self.arm(ui, t, Target::Mark(1), "Mark B in 3 s");
                self.arm(ui, t, Target::Mark(0), "Mark A in 3 s");
            }
        });
        let now = Instant::now();
        let next = if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F8)) {
            Some(Ok(if pixel {
                Target::Pixel
            } else {
                Target::Mark(0)
            }))
        } else if !pixel && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F9)) {
            Some(Ok(Target::Mark(1)))
        } else {
            self.timer.as_ref().and_then(|timer| timer.poll(now))
        };
        if let Some(result) = next {
            self.cancel();
            shell.notice(
                result
                    .and_then(|target| self.capture(target))
                    .unwrap_or_else(|e| e),
            );
        }
        if pixel {
            ui.label(pulse_ui::small(t, "Point anywhere before the timer ends, or press F8 with this app focused. One pixel, no screenshot."));
            self.mixer.show(ui, shell);
        } else {
            ui.label(pulse_ui::small(t, "Point at each end before its timer ends, or mark instantly with F8 (A) and F9 (B) while this app has focus."));
            self.ruler(ui, shell);
        }
    }

    fn ruler(&mut self, ui: &mut Ui, shell: &mut Shell) {
        let t = shell.t;
        pulse_ui::card_row(ui, t, 2, |cols| {
            for (i, col) in cols.iter_mut().enumerate() {
                col.scope(|ui| {
                    ui.horizontal(|ui| {
                        pulse_ui::badge(ui, t, ["A", "B"][i]);
                        if let Some((x, y)) = self.marks[i] {
                            ui.monospace(format!("x {x}    y {y}"));
                        } else {
                            ui.label(pulse_ui::small(t, "Not marked"));
                        }
                    });
                });
            }
        });
        let [Some(a), Some(b)] = self.marks else {
            pulse_ui::empty(
                ui,
                t,
                "\u{e7ad}",
                "Measure across displays",
                "Mark both points to see their pixel distance and direction.",
            );
            if self.marks.iter().any(Option::is_some) && ui.button("Clear mark").clicked() {
                self.marks = [None; 2];
                self.cancel();
            }
            return;
        };
        let readout = measurement(a, b);
        pulse_ui::panel(ui, t, |ui| {
            let height = (ui.ctx().content_rect().height() - 370.).clamp(150., 410.);
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 10, t.base);
            let c = rect.center();
            let d = vec2(b.0 as f32 - a.0 as f32, b.1 as f32 - a.1 as f32);
            let r = rect.shrink(30.);
            let scale = (r.width() / d.x.abs().max(1.)).min(r.height() / d.y.abs().max(1.));
            let start = c - d * (scale * 0.5);
            let end = c + d * (scale * 0.5);
            let corner = pos2(end.x, start.y);
            for side in [[start, corner], [corner, end]] {
                p.line_segment(side, Stroke::new(1.5_f32, t.sub));
            }
            p.line_segment([start, end], Stroke::new(2_f32, t.accent));
            for (pos, label) in [(start, "A"), (end, "B")] {
                p.circle_filled(pos, 12., t.accent);
                p.text(
                    pos,
                    Align2::CENTER_CENTER,
                    label,
                    pulse_ui::bold(14.),
                    t.contrast,
                );
            }
            ui.label(pulse_ui::section(&readout));
            ui.label(pulse_ui::small(t, "Coordinate difference, not inclusive pixel count. Angle runs clockwise from right."));
        });
        ui.horizontal_wrapped(|ui| {
            if pulse_ui::primary(ui, t, "Copy measurement").clicked() {
                ui.ctx().copy_text(format!("A {a:?} → B {b:?}: {readout}"));
                shell.notice("Measurement copied.");
            }
            if ui.button("Swap ends").clicked() {
                self.marks.swap(0, 1);
                self.cancel();
            }
            if ui.button("Clear").clicked() {
                self.marks = [None; 2];
                self.cancel();
            }
        });
    }
}

fn measurement(a: Point, b: Point) -> String {
    let dx = f64::from(b.0) - f64::from(a.0);
    let dy = f64::from(b.1) - f64::from(a.1);
    if dx == 0. && dy == 0. {
        return "0 px   ·   Same position".into();
    }
    let angle = dy.atan2(dx).to_degrees().rem_euclid(360.);
    format!(
        "{:.2} px    ·    Δx {dx:+}    Δy {dy:+}    ·    {angle:.1}°",
        dx.hypot(dy)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_timer_cannot_pick_a_pixel_after_wake() {
        let due = Instant::now();
        let timer = Timer {
            target: Target::Pixel,
            due,
        };
        assert!(timer.poll(due - Duration::from_millis(20)).is_none());
        assert_eq!(timer.poll(due), Some(Ok(Target::Pixel)));
        assert!(timer.poll(due + Duration::from_secs(4)).unwrap().is_err());
    }

    #[test]
    fn ruler_measures_between_displays_and_uses_screen_y() {
        let result = measurement((-3, 4), (0, 0));
        assert!(result.contains("5.00 px") && result.contains("306.9°"));
        assert!(measurement((0, 0), (0, 10)).contains("90.0°"));
        assert!(!measurement((4, 5), (4, 5)).contains('°'));
    }
}
