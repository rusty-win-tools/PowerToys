use pulse_ui::{Palette, egui::*};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use windows_sys::Win32::{
    Foundation::SYSTEMTIME,
    System::SystemInformation::{GetLocalTime, GetSystemTime},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clock {
    utc: bool,
    twelve_hour: bool,
    seconds: bool,
    date: bool,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            utc: false,
            twelve_hour: false,
            seconds: true,
            date: true,
        }
    }
}

impl Clock {
    pub fn edit(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.utc, false, "Local time");
            ui.selectable_value(&mut self.utc, true, "UTC");
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.twelve_hour, "12-hour clock");
            ui.checkbox(&mut self.seconds, "Seconds");
            ui.checkbox(&mut self.date, "Date");
        });
    }

    fn display(&self, time: &SYSTEMTIME) -> String {
        let (hour, suffix) = if self.twelve_hour {
            (
                (time.wHour + 11) % 12 + 1,
                if time.wHour >= 12 { " PM" } else { " AM" },
            )
        } else {
            (time.wHour, "")
        };
        let minutes = time.wMinute;
        if self.seconds {
            format!("{hour:02}:{minutes:02}:{:02}{suffix}", time.wSecond)
        } else {
            format!("{hour:02}:{minutes:02}{suffix}")
        }
    }

    pub fn show(&self, ui: &Ui, t: Palette) {
        let mut now = SYSTEMTIME::default();
        unsafe {
            if self.utc {
                GetSystemTime(&mut now)
            } else {
                GetLocalTime(&mut now)
            }
        }
        let next = if self.seconds {
            1
        } else {
            60u64.saturating_sub(u64::from(now.wSecond)).max(1)
        };
        ui.ctx().request_repaint_after(Duration::from_millis(
            next * 1000 - u64::from(now.wMilliseconds),
        ));
        let mut area = ui.max_rect().shrink(5.);
        let zone = if self.utc { "UTC" } else { "Local" };
        if area.height() > 48. {
            let caption = if self.date {
                format!(
                    "{zone}   ·   {:04}-{:02}-{:02}",
                    now.wYear, now.wMonth, now.wDay
                )
            } else {
                zone.to_owned()
            };
            let caption_area = Rect::from_min_max(area.left_bottom() - vec2(0., 22.), area.max);
            pulse_ui::text(
                ui,
                caption_area,
                &caption,
                pulse_ui::bold(13.),
                t.sub,
                Align::Center,
            );
            area.max.y = caption_area.top();
        }
        super::readout(ui, area, &self.display(&now), t.ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midnight_and_noon_show_correct_meridiem_with_optional_seconds() {
        let mut time = SYSTEMTIME {
            wMinute: 5,
            wSecond: 7,
            ..Default::default()
        };
        let mut clock = Clock::default();
        assert_eq!(clock.display(&time), "00:05:07");
        clock.twelve_hour = true;
        assert_eq!(clock.display(&time), "12:05:07 AM");
        time.wHour = 12;
        clock.seconds = false;
        assert_eq!(clock.display(&time), "12:05 PM");
        time.wHour = 23;
        assert_eq!(clock.display(&time), "11:05 PM");
    }
}
