use crate::gesture::{Point, Stroke};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub window: isize,
    pub pid: u32,
    pub tid: u32,
}

#[derive(Clone, Copy)]
pub enum Event {
    Down(Point),
    Move(Point),
    Up(Point),
    Check,
}

struct Drawing {
    start: Instant,
    target: Target,
    origin: Point,
    stroke: Stroke,
}

#[derive(Default)]
pub struct Hold {
    drawing: Option<Drawing>,
    swallow_up: bool,
}

pub enum Result {
    Finished(Target, Stroke),
    Cancelled,
}

impl Hold {
    pub fn tracking(&self) -> bool {
        self.drawing.is_some()
    }

    // A missing target also means the exact modifier chord is no longer held.
    pub fn step(
        &mut self,
        event: Event,
        target: Option<Target>,
        now: Instant,
    ) -> (bool, Option<Result>) {
        if let Event::Down(origin) = event {
            self.swallow_up = target.is_some();
            self.drawing = target.map(|target| {
                let mut stroke = Stroke::default();
                stroke.push([0., 0.]);
                Drawing {
                    start: now,
                    target,
                    origin,
                    stroke,
                }
            });
            return (self.swallow_up, None);
        }
        let consume = matches!(event, Event::Up(_)) && std::mem::take(&mut self.swallow_up);
        let Some(drawing) = self.drawing.as_mut() else {
            return (consume, None);
        };
        if target != Some(drawing.target)
            || now.duration_since(drawing.start) > Duration::from_secs(6)
        {
            self.drawing = None;
            return (consume, Some(Result::Cancelled));
        }
        if let Event::Move(p) | Event::Up(p) = event {
            drawing
                .stroke
                .push([p[0] - drawing.origin[0], p[1] - drawing.origin[1]]);
        }
        if matches!(event, Event::Up(_)) {
            let d = self.drawing.take().unwrap();
            return (consume, Some(Result::Finished(d.target, d.stroke)));
        }
        (consume, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const APP: Target = Target {
        window: 1,
        pid: 2,
        tid: 3,
    };

    #[test]
    fn ordinary_input_passes_and_activation_cannot_start_mid_drag() {
        let mut hold = Hold::default();
        let now = Instant::now();
        for (event, target) in [
            (Event::Down([100., 20.]), None),
            (Event::Move([200., 20.]), Some(APP)),
            (Event::Up([300., 20.]), Some(APP)),
        ] {
            let (swallow, result) = hold.step(event, target, now);
            assert!(!swallow && result.is_none() && !hold.tracking());
        }
    }

    #[test]
    fn button_edges_consumed_but_pointer_moves_pass_through() {
        let mut hold = Hold::default();
        let now = Instant::now();
        assert!(hold.step(Event::Down([-300., 12.]), Some(APP), now).0);
        assert!(!hold.step(Event::Move([-250., 12.]), Some(APP), now).0);
        let (consume, result) = hold.step(Event::Up([-230., 12.]), Some(APP), now);
        assert!(consume);
        let Some(Result::Finished(_, stroke)) = result else {
            panic!()
        };
        assert_eq!(stroke.points, vec![[0., 0.], [50., 0.], [70., 0.]]);
        assert!(!hold.tracking());
    }

    #[test]
    fn lost_modifiers_changed_focus_and_timeouts_cannot_be_resumed() {
        let mut hold = Hold::default();
        let now = Instant::now();
        for (target, time) in [
            (None, now),
            (Some(Target { window: 5, ..APP }), now),
            (Some(APP), now + Duration::from_secs(7)),
        ] {
            hold.step(Event::Down([0., 0.]), Some(APP), now);
            assert!(matches!(
                hold.step(Event::Check, target, time).1,
                Some(Result::Cancelled)
            ));
            let (consume, result) = hold.step(Event::Up([60., 0.]), Some(APP), time);
            assert!(consume && result.is_none());
            assert!(!hold.step(Event::Up([60., 0.]), Some(APP), time).0);
        }
    }
}
