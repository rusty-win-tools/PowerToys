use pulse_ui::{Palette, egui::*};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    },
};

#[derive(Clone, Copy)]
struct Cpu {
    idle: u64,
    kernel: u64,
    user: u64,
}

impl Cpu {
    fn sample() -> Option<Self> {
        let mut times = [FILETIME::default(); 3];
        if unsafe { GetSystemTimes(&mut times[0], &mut times[1], &mut times[2]) } == 0 {
            return None;
        }
        let [idle, kernel, user] =
            times.map(|t| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime));
        Some(Self { idle, kernel, user })
    }

    fn usage_since(self, old: Self) -> Option<f32> {
        // GetSystemTimes includes idle time in the kernel counter.
        let total = self
            .kernel
            .checked_sub(old.kernel)?
            .checked_add(self.user.checked_sub(old.user)?)?;
        if total == 0 {
            return None;
        }
        let busy = total.checked_sub(self.idle.checked_sub(old.idle)?)?;
        Some(busy as f32 / total as f32)
    }
}

fn ram() -> Option<(u64, u64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 || status.ullTotalPhys == 0 {
        return None;
    }
    Some((
        status.ullTotalPhys.checked_sub(status.ullAvailPhys)?,
        status.ullTotalPhys,
    ))
}

#[derive(Default)]
pub struct Monitor {
    last: Option<Instant>,
    previous: Option<Cpu>,
    usage: Option<f32>,
    memory: Option<(u64, u64)>,
}

impl Monitor {
    fn refresh(&mut self, ctx: &Context) {
        let elapsed = self.last.map_or(Duration::MAX, |at| at.elapsed());
        let period = Duration::from_secs(1);
        if elapsed < period {
            ctx.request_repaint_after(period - elapsed);
            return;
        }
        let current = Cpu::sample();
        self.usage = self
            .previous
            .zip(current)
            .filter(|_| elapsed < Duration::from_secs(5))
            .and_then(|(old, now)| now.usage_since(old));
        self.previous = current;
        self.memory = ram();
        self.last = Some(Instant::now());
        ctx.request_repaint_after(period);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
enum Metric {
    #[default]
    Both,
    Cpu,
    Memory,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct System {
    metric: Metric,
    capacity: bool,
}

impl System {
    pub fn edit(&mut self, ui: &mut Ui, t: Palette) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.metric, Metric::Both, "CPU + memory");
            ui.selectable_value(&mut self.metric, Metric::Cpu, "CPU only");
            ui.selectable_value(&mut self.metric, Metric::Memory, "Memory only");
        });
        if self.metric != Metric::Cpu {
            ui.checkbox(&mut self.capacity, "Show used / total physical memory");
        }
        ui.label(pulse_ui::small(
            t,
            "Local Windows counters, refreshed once a second. No process names or history.",
        ));
    }

    pub fn show(&self, ui: &Ui, t: Palette, monitor: &mut Monitor) {
        monitor.refresh(ui.ctx());
        let area = ui.max_rect().shrink2(vec2(8., 4.));
        let mut cpu_area = area;
        let mut ram_area = area;
        if self.metric == Metric::Both {
            cpu_area.max.y = area.center().y;
            ram_area.min.y = area.center().y;
        }
        if self.metric != Metric::Memory {
            let status = if monitor.previous.is_none() {
                "Unavailable"
            } else {
                "Sampling…"
            };
            metric(ui, t, cpu_area, "CPU", monitor.usage, status, t.series[0]);
        }
        if self.metric != Metric::Cpu {
            let fraction = monitor
                .memory
                .map(|(used, total)| used as f32 / total as f32);
            if let Some((used, total)) = monitor.memory
                && self.capacity
                && ram_area.height() > 63.
                && area.width() > 145.
            {
                let caption =
                    Rect::from_min_max(ram_area.left_bottom() - vec2(0., 21.), ram_area.max);
                pulse_ui::text(
                    ui,
                    caption,
                    &format!("{} / {}", pulse_ui::bytes(used), pulse_ui::bytes(total)),
                    FontId::proportional(13.),
                    t.sub,
                    Align::Center,
                );
                ram_area.max.y = caption.top();
            }
            metric(ui, t, ram_area, "RAM", fraction, "Unavailable", t.series[2]);
        }
    }
}

fn metric(
    ui: &Ui,
    t: Palette,
    mut area: Rect,
    name: &str,
    value: Option<f32>,
    waiting: &str,
    color: Color32,
) {
    if let Some(fraction) = value {
        if area.height() > 34. {
            let mut track =
                Rect::from_min_max(area.left_bottom() - vec2(0., 10.), area.max - vec2(0., 4.));
            ui.painter().rect_filled(track, 3, t.line);
            track.max.x = track.left() + track.width() * fraction;
            ui.painter().rect_filled(track, 3, color);
            area.max.y -= 12.;
        }
        super::readout(ui, area, &format!("{name}  {:.0}%", fraction * 100.), color);
    } else {
        pulse_ui::text(
            ui,
            area,
            &format!("{name}  ·  {waiting}"),
            pulse_ui::bold(13.),
            t.sub,
            Align::Center,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_usage_subtracts_idle_and_rejects_zero_or_reset_intervals() {
        let old = Cpu {
            idle: 100,
            kernel: 140,
            user: 60,
        };
        let now = Cpu {
            idle: 160,
            kernel: 220,
            user: 80,
        };
        assert_eq!(now.usage_since(old), Some(0.4));
        assert_eq!(old.usage_since(now), None);
        assert_eq!(old.usage_since(old), None);
        assert_eq!(Cpu { idle: 250, ..now }.usage_since(old), None);
    }
}
