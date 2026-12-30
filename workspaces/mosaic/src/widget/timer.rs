use pulse_ui::{Palette, egui::*};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// Store a deadline, not the last rendered second. No per-tick saves or background alarm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum State {
    Paused { left_ms: u64 },
    Running { end_ms: u64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Countdown {
    seconds: u32,
    state: State,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn digits(ms: u64) -> String {
    let seconds = ms.div_ceil(1000);
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

impl Countdown {
    pub fn new(seconds: u32) -> Self {
        Self {
            seconds,
            state: State::Paused {
                left_ms: u64::from(seconds) * 1000,
            },
        }
    }

    fn duration_ms(&self) -> u64 {
        u64::from(self.seconds) * 1000
    }

    pub fn valid(&self) -> bool {
        (1..86_400).contains(&self.seconds)
            && match self.state {
                State::Paused { left_ms } => left_ms <= self.duration_ms(),
                State::Running { end_ms } => end_ms <= 253_402_300_799_999,
            }
    }

    fn remaining(&self, now: u64) -> u64 {
        match self.state {
            State::Paused { left_ms } => left_ms,
            State::Running { end_ms } => end_ms.saturating_sub(now).min(self.duration_ms()),
        }
    }

    fn toggle(&mut self, now: u64) {
        let left_ms = self.remaining(now);
        self.state = if matches!(self.state, State::Running { .. }) && left_ms > 0 {
            State::Paused { left_ms }
        } else {
            let ms = if left_ms > 0 {
                left_ms
            } else {
                self.duration_ms()
            };
            State::Running {
                end_ms: now.saturating_add(ms),
            }
        };
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.seconds);
    }

    pub fn edit(&mut self, ui: &mut Ui, t: Palette) {
        let (mut m, mut s) = (self.seconds / 60, self.seconds % 60);
        ui.horizontal(|ui| {
            ui.label("Duration");
            ui.add(DragValue::new(&mut m).range(0..=1439).suffix(" min"));
            ui.add(DragValue::new(&mut s).range(0..=59).suffix(" sec"));
        });
        if self.seconds != m * 60 + s {
            *self = Self::new(m * 60 + s);
        }
        if self.seconds == 0 {
            ui.colored_label(t.warning, "Enter at least one second.");
        }
        ui.label(pulse_ui::small(t, "Changing duration resets the timer. Running timers count down while hidden or closed. Completion is visual only."));
    }

    pub fn controls(&mut self, ui: &mut Ui) {
        let now = now_ms();
        let left = self.remaining(now);
        let text = if left == 0 {
            "Again"
        } else if matches!(self.state, State::Running { .. }) {
            "Pause"
        } else if left == self.duration_ms() {
            "Start"
        } else {
            "Resume"
        };
        if ui.button(text).clicked() {
            self.toggle(now);
        }
        if ui.button("Reset").clicked() {
            self.reset();
        }
    }

    pub fn show(&mut self, ui: &mut Ui, t: Palette) {
        let mut area = ui.max_rect().shrink(6.);
        if area.width() >= 176. && area.height() >= 80. {
            let buttons =
                Rect::from_center_size(area.center_bottom() - vec2(0., 16.), vec2(148., 32.));
            let mut controls = ui.new_child(
                UiBuilder::new()
                    .max_rect(buttons)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            controls.spacing_mut().button_padding = vec2(8., 4.);
            controls.spacing_mut().interact_size.y = 30.;
            self.controls(&mut controls);
            area.max.y = buttons.top() - 7.;
        }
        let left = self.remaining(now_ms());
        let running = matches!(self.state, State::Running { .. }) && left > 0;
        if running {
            ui.ctx()
                .request_repaint_after(Duration::from_millis(1 + (left - 1) % 1000));
        }
        let color = if left == 0 {
            t.danger
        } else if running {
            t.series[0]
        } else {
            t.ink
        };
        if area.height() >= 40. {
            let mut track = Rect::from_min_max(area.left_bottom() - vec2(0., 5.), area.max);
            ui.painter().rect_filled(track, 3, t.line);
            track.max.x = track.left() + track.width() * left as f32 / self.duration_ms() as f32;
            ui.painter().rect_filled(track, 3, color);
            area.max.y -= 10.;
        }
        let value = if left == 0 {
            "Time’s up".to_owned()
        } else {
            digits(left)
        };
        super::readout(ui, area, &value, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_save_resume_expire_and_restart_use_real_elapsed_time() {
        let mut timer = Countdown::new(62);
        timer.toggle(100);
        assert_eq!(digits(timer.remaining(1600)), "01:01");
        timer.toggle(1600);
        assert_eq!(timer.remaining(51_600), 60_500);
        timer.toggle(51_600);
        let mut restored: Countdown =
            serde_json::from_str(&serde_json::to_string(&timer).unwrap()).unwrap();
        assert_eq!(restored.remaining(111_600), 500);
        assert_eq!(digits(restored.remaining(111_600)), "00:01");
        assert_eq!(restored.remaining(120_000), 0);
        restored.toggle(120_000);
        assert_eq!(restored.remaining(121_000), 61_000);
        restored.reset();
        assert_eq!(restored, Countdown::new(62));
    }

    #[test]
    fn duration_is_bounded_and_clock_rollback_cannot_exceed_it() {
        assert!(!Countdown::new(0).valid());
        assert!(!Countdown::new(86_400).valid());
        let mut timer = Countdown::new(3661);
        timer.toggle(10_000);
        assert_eq!(digits(timer.remaining(0)), "01:01:01");
        timer.state = State::Paused { left_ms: 9_999_999 };
        assert!(!timer.valid());
    }
}
