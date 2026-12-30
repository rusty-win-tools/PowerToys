use crate::looks::{Brush, Effect};
use pulse_ui::egui::{Color32, Painter, Pos2, Stroke, Vec2, vec2};
use std::{collections::VecDeque, f32::consts::TAU};

const CAPACITY: usize = 72;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Dot(Pos2, f32, Color32),
    Ring(Pos2, f32, f32, Color32),
    Line(Pos2, Pos2, f32, Color32),
}

impl Mark {
    pub fn paint(self, painter: &Painter) {
        match self {
            Self::Dot(p, radius, color) => painter.circle_filled(p, radius, color),
            Self::Ring(p, radius, width, color) => {
                painter.circle_stroke(p, radius, Stroke::new(width, color))
            }
            Self::Line(a, b, width, color) => {
                painter.line_segment([a, b], Stroke::new(width, color))
            }
        };
    }
}

struct Bead {
    p: Pos2,
    born: f64,
    direction: Vec2,
    speed: f32,
    serial: u32,
}

#[derive(Default)]
pub struct Trail {
    points: VecDeque<Bead>,
    previous: Option<(f64, Pos2)>,
    remainder: f32,
    serial: u32,
}

impl Trail {
    pub fn active(&self) -> bool {
        !self.points.is_empty()
    }

    fn push(&mut self, born: f64, p: Pos2, direction: Vec2, speed: f32) {
        if self.points.len() >= CAPACITY {
            self.points.pop_front();
        }
        self.serial = self.serial.wrapping_add(1);
        self.points.push_back(Bead {
            p,
            born,
            direction,
            speed,
            serial: self.serial,
        });
    }

    fn begin(&mut self, now: f64, p: Pos2) {
        self.points.clear();
        self.remainder = 0.;
        self.push(now, p, Vec2::X, 0.);
    }

    pub fn step(&mut self, brush: Brush, now: f64, pointer: Option<Pos2>) {
        let ttl = brush.lifetime();
        self.points.retain(|pt| now - pt.born < ttl);
        let Some(p) = pointer.filter(|p| p.is_finite()) else {
            self.previous = None;
            return;
        };
        let Some((last, prev)) = self.previous.replace((now, p)) else {
            self.begin(now, p);
            return;
        };
        let dt = now - last;
        let length = p.distance(prev);
        if length < 0.01 {
            return;
        }
        if length > 210. || !(0. ..=0.20).contains(&dt) || !self.active() {
            self.begin(now, p);
            return;
        }
        let direction = (p - prev) / length;
        let speed = (length / (dt.max(0.001) as f32 * 900.)).min(1.);
        let base = match brush.look.effect {
            Effect::Ribbon => 5.,
            Effect::Stars => 12.,
            Effect::Bubbles => 18.,
            Effect::Flowers => 26.,
            Effect::Echo => 29.,
            Effect::Confetti => 9.,
        };
        // Emit at fixed travel intervals, including on low-frequency pointer devices.
        let gap = base * (1.4 - f32::from(brush.look.intensity) * 0.005);
        let mut at = gap - self.remainder;
        while at <= length {
            let t = at / length;
            self.push(
                last + dt * f64::from(t),
                prev + direction * at,
                direction,
                speed,
            );
            at += gap;
        }
        self.remainder = (self.remainder + length) % gap;
        if self.points.back().is_some_and(|pt| now - pt.born > 0.095) {
            self.push(now, p, direction, speed);
            self.remainder = 0.;
        }
    }

    pub fn draw(&self, brush: Brush, now: f64, offset: Vec2, mut emit: impl FnMut(Mark)) {
        let look = brush.look;
        let [r, g, b] = look.color;
        let color = Color32::from_rgb(r, g, b);
        let contrast = Color32::from_rgb(g, b, r).lerp_to_gamma(Color32::WHITE, 0.17);
        let light = color.lerp_to_gamma(Color32::WHITE, 0.80);
        let intensity = f32::from(look.intensity) / 100.;
        let size = f32::from(look.size) / 100. * if brush.reduced { 0.74 } else { 1. };
        let mut last = None;
        for dot in &self.points {
            let age = ((now - dot.born) / brush.lifetime()).clamp(0., 1.) as f32;
            let phase = if brush.reduced { 0. } else { age };
            let fade = (1. - age) * (1. - age * 0.35) * intensity;
            let random = ((dot.serial % 4093) as f32 * 0.618_034).fract();
            let angle = random * TAU;
            let scale = size * (0.64 + 0.48 * random + 0.23 * dot.speed);
            let p = dot.p + offset;
            let tint = color.lerp_to_gamma(contrast, random * 0.72);
            let drift = Vec2::angled(angle) * phase * (22. + 24. * dot.speed);
            match look.effect {
                Effect::Ribbon => {
                    let wave = ((dot.serial % 6144) as f32 * 0.23 + phase * 3.).sin();
                    let side = vec2(-dot.direction.y, dot.direction.x) * (wave * 8. * size);
                    let thread = p + side;
                    let width = size * (2. + 5. * (1. - phase) + 2. * dot.speed);
                    if let Some((core, edge)) = last {
                        emit(Mark::Line(
                            core,
                            p,
                            width * 2.25,
                            color.gamma_multiply(fade * 0.21),
                        ));
                        emit(Mark::Line(core, p, width, color.gamma_multiply(fade)));
                        emit(Mark::Line(
                            edge,
                            thread,
                            width * 0.42,
                            contrast.gamma_multiply(fade),
                        ));
                        emit(Mark::Line(core, p, size * 1.35, light.gamma_multiply(fade)));
                    }
                    last = Some((p, thread));
                    if dot.serial == self.serial {
                        emit(Mark::Dot(p, width * 0.71, light.gamma_multiply(fade)));
                    }
                }
                Effect::Stars => {
                    let center = p + drift - vec2(0., 18. * phase);
                    let radius = (11. - 6. * phase) * scale;
                    let ray = Vec2::angled(angle + phase * 1.15) * radius;
                    let cross = vec2(-ray.y, ray.x) * 0.73;
                    emit(Mark::Dot(
                        center,
                        radius * 1.2,
                        tint.gamma_multiply(fade * 0.17),
                    ));
                    for axis in [ray, cross] {
                        emit(Mark::Line(
                            center - axis,
                            center + axis,
                            2.5 * scale,
                            tint.gamma_multiply(fade),
                        ));
                    }
                    emit(Mark::Dot(center, radius * 0.3, light.gamma_multiply(fade)));
                }
                Effect::Bubbles => {
                    let center = p + vec2(drift.x * 0.56, -phase * (34. + 35. * random));
                    let radius = (7. + 10. * phase) * scale;
                    emit(Mark::Dot(center, radius, tint.gamma_multiply(fade * 0.18)));
                    emit(Mark::Ring(
                        center,
                        radius,
                        1.8 * size,
                        tint.gamma_multiply(fade),
                    ));
                    emit(Mark::Dot(
                        center - Vec2::splat(radius * 0.4),
                        radius * 0.2,
                        light.gamma_multiply(fade),
                    ));
                }
                Effect::Flowers => {
                    let center = p + drift * 0.54;
                    let radius = (5. + 4. * phase) * scale;
                    for petal in 0..5 {
                        let axis = Vec2::angled(angle + phase * 1.8 + TAU * petal as f32 / 5.);
                        emit(Mark::Dot(
                            center + axis * radius,
                            radius * 0.69,
                            tint.gamma_multiply(fade),
                        ));
                    }
                    emit(Mark::Dot(
                        center,
                        radius * 0.60,
                        Color32::from_rgb(255, 204, 65).gamma_multiply(fade),
                    ));
                }
                Effect::Echo => {
                    let radius = (7. + 39. * phase) * size;
                    emit(Mark::Ring(
                        p,
                        radius,
                        2.2 * size,
                        color.gamma_multiply(fade),
                    ));
                    emit(Mark::Ring(
                        p,
                        radius * 0.72,
                        1.4 * size,
                        contrast.gamma_multiply(fade * 0.75),
                    ));
                    emit(Mark::Dot(p, 2.8 * size, light.gamma_multiply(fade)));
                }
                Effect::Confetti => {
                    let center = p + drift * 1.22 + vec2(0., 80. * phase.powi(2) - 29. * phase);
                    let axis = Vec2::angled(angle + phase * 4.) * (5. * scale);
                    let paint = [tint, contrast, color, light][dot.serial as usize % 4]
                        .gamma_multiply(fade);
                    if dot.serial.is_multiple_of(5) {
                        emit(Mark::Dot(center, 3.7 * scale, paint));
                    } else {
                        emit(Mark::Line(center - axis, center + axis, 4.2 * scale, paint));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looks::GALLERY;
    use pulse_ui::egui::pos2;

    fn stroke(brush: Brush, ticks: usize) -> Trail {
        let mut trail = Trail::default();
        for i in 0..=ticks {
            let t = i as f32 / ticks as f32;
            trail.step(brush, 0.12 * f64::from(t), Some(pos2(180. * t, 66.)));
        }
        trail
    }

    #[test]
    fn interpolation_is_independent_of_pointer_sample_rate() {
        let brush = Brush::default();
        let slow = stroke(brush, 3);
        let fast = stroke(brush, 24);
        assert!(slow.points.len() > 15);
        assert_eq!(slow.points.len(), fast.points.len());
        for (p, q) in slow.points.iter().zip(fast.points) {
            assert!(p.p.distance(q.p) < 0.001);
            assert!((p.born - q.born).abs() < 0.0001);
        }
    }

    #[test]
    fn no_trail_bridges_pointer_exit_or_monitor_jump() {
        let brush = Brush::default();
        let mut trail = stroke(brush, 6);
        trail.step(brush, 0.13, None);
        trail.step(brush, 0.14, Some(pos2(15., 7.)));
        trail.step(brush, 0.15, Some(pos2(-1200., 7.)));
        let mut lines = 0;
        trail.draw(brush, 0.15, Vec2::ZERO, |m| {
            lines += usize::from(matches!(m, Mark::Line(..)))
        });
        assert_eq!(lines, 0);
        trail.step(brush, 2., Some(pos2(-1200., 7.)));
        assert!(!trail.active());
    }

    #[test]
    fn reduced_motion_removes_drift_and_forces_an_early_fade() {
        let brush = Brush {
            look: GALLERY[2].1,
            reduced: true,
        };
        let mut trail = stroke(brush, 8);
        let geometry = |time| {
            let mut circles = Vec::new();
            trail.draw(brush, time, Vec2::ZERO, |m| {
                if let Mark::Ring(center, radius, ..) = m {
                    circles.push((center, radius));
                }
            });
            circles
        };
        assert!(!geometry(0.12).is_empty());
        assert_eq!(geometry(0.12), geometry(0.17));
        trail.step(brush, 0.31, None);
        assert!(!trail.active());
    }

    #[test]
    fn prolonged_high_speed_scrubbing_bounds_work_and_expires_at_rest() {
        for (_, look) in GALLERY {
            let brush = Brush {
                look,
                reduced: false,
            };
            let mut trail = Trail::default();
            for i in 0..500 {
                trail.step(
                    brush,
                    i as f64 * 0.001,
                    Some(pos2((i % 2) as f32 * 162., 0.)),
                );
            }
            assert!(trail.points.len() <= CAPACITY);
            let mut count = 0;
            trail.draw(brush, 0.5, Vec2::ZERO, |_| count += 1);
            assert!((1..=CAPACITY * 6).contains(&count));
            trail.step(brush, 2., None);
            assert!(!trail.active());
        }
    }
}
