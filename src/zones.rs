use crate::{
    desktop::{Bounds, Display, Session, Window, WindowId},
    native::Windows,
};
use anyhow::{Result, ensure};
use pulse_ui::{self as p, Shell, egui::*};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Layout {
    cells: Vec<[i32; 4]>,
    inset: i32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            cells: vec![[0, 0, 1000, 1000]],
            inset: 6,
        }
    }
}

impl Layout {
    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=12).contains(&self.cells.len()) && (0..=32).contains(&self.inset),
            "Invalid layout size."
        );
        let mut area = 0;
        for (i, &[l, t, r, b]) in self.cells.iter().enumerate() {
            ensure!(
                [l, t, r, b].iter().all(|v| (0..=1000).contains(v)) && r - l >= 80 && b - t >= 80,
                "Zones need at least 8% on each axis."
            );
            for &[x, y, u, v] in &self.cells[..i] {
                ensure!(r <= x || l >= u || b <= y || t >= v, "Overlapping zones.");
            }
            area += (r - l) * (b - t);
        }
        ensure!(area == 1_000_000, "Zones must cover the display.");
        Ok(())
    }

    fn split(&self, index: usize, axis: usize, percent: i32) -> Result<Self> {
        let mut layout = self.clone();
        let mut extra = self.cells[index];
        let cut = extra[axis] + (extra[axis + 2] - extra[axis]) * percent / 100;
        extra[axis] = cut;
        layout.cells[index][axis + 2] = cut;
        layout.cells.push(extra);
        layout.validate()?;
        Ok(layout)
    }

    fn bounds(&self, work: Bounds, i: usize) -> Bounds {
        let [l, t, r, b] = self.cells[i];
        let x = |v| work.w * v / 1000;
        let y = |v| work.h * v / 1000;
        let (w, h) = (x(r) - x(l), y(b) - y(t));
        let gap = self.inset.min((w.min(h) - 1) / 2).max(0);
        Bounds {
            x: work.x + x(l) + gap,
            y: work.y + y(t) + gap,
            w: w - 2 * gap,
            h: h - 2 * gap,
        }
    }
}

type Saved = BTreeMap<String, Layout>;
fn read(path: &Path) -> Result<Saved> {
    if !path.try_exists()? {
        return Ok(Saved::new());
    }
    ensure!(
        path.metadata()?.len() < 512 * 1024,
        "Layout library too large."
    );
    let saved: Saved = serde_json::from_slice(&std::fs::read(path)?)?;
    ensure!(saved.len() <= 64, "Too many saved layouts.");
    for l in saved.values() {
        l.validate()?;
    }
    Ok(saved)
}

pub struct Editor {
    saved: Saved,
    error: Option<String>,
    name: String,
    layout: Layout,
    screen: Option<Display>,
    selected: usize,
    split: i32,
    history: Vec<Layout>,
    assigned: Vec<Option<WindowId>>,
    undo: Vec<Window>,
}

impl Editor {
    pub fn new(dir: &Path) -> Self {
        let saved = read(&dir.join("zones.json"));
        Self {
            error: saved.as_ref().err().map(ToString::to_string),
            saved: saved.unwrap_or_default(),
            name: String::new(),
            layout: Layout::default(),
            screen: None,
            selected: 0,
            split: 50,
            history: Vec::new(),
            assigned: vec![None],
            undo: Vec::new(),
        }
    }

    fn load(&mut self, layout: Layout) {
        self.selected = 0;
        self.assigned = vec![None; layout.cells.len()];
        self.history.clear();
        self.layout = layout;
    }

    fn library(&mut self, ui: &mut Ui, shell: &mut Shell) {
        if let Some(error) = &self.error {
            ui.colored_label(
                shell.t.warning,
                format!("Repair zones.json to save layouts: {error}"),
            );
            return;
        }
        let mut edit = None;
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.name)
                    .hint_text("Layout name")
                    .char_limit(40)
                    .desired_width(170.),
            );
            let name = self.name.trim();
            let exists = self.saved.contains_key(name);
            if ui
                .add_enabled(
                    !name.is_empty() && (exists || self.saved.len() < 64),
                    Button::new(if exists {
                        "Replace layout"
                    } else {
                        "Save layout"
                    }),
                )
                .clicked()
            {
                let mut saved = self.saved.clone();
                saved.insert(name.into(), self.layout.clone());
                edit = Some(saved);
            }
            ui.menu_button(format!("Saved layouts ({})", self.saved.len()), |ui| {
                let mut pick = None;
                ScrollArea::vertical().max_height(250.).show(ui, |ui| {
                    for (name, layout) in &self.saved {
                        ui.horizontal(|ui| {
                            if ui.button(name).clicked() {
                                pick = Some((name.clone(), layout.clone()));
                                ui.close();
                            }
                            ui.menu_button("Remove", |ui| {
                                if ui.button("Confirm removal").clicked() {
                                    let mut saved = self.saved.clone();
                                    saved.remove(name);
                                    edit = Some(saved);
                                    ui.close();
                                }
                            });
                        });
                    }
                });
                if let Some((name, layout)) = pick {
                    self.name = name;
                    self.load(layout);
                }
            });
        });
        if let Some(saved) = edit {
            let store = || -> Result<()> {
                Ok(p::save(
                    &shell.dir.join("zones.json"),
                    serde_json::to_vec(&saved)?,
                )?)
            };
            match store() {
                Ok(()) => {
                    self.saved = saved;
                    shell.notice("Layouts saved without window titles.");
                }
                Err(e) => shell.notice(format!("Could not save: {e}")),
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        shell: &mut Shell,
        session: &Session<Windows>,
        screens: &[Display],
        windows: &[Window],
    ) {
        let t = shell.t;
        self.library(ui, shell);
        if !self.screen.is_some_and(|s| screens.contains(&s)) {
            self.screen = screens.first().copied();
            self.assigned.fill(None);
        }
        ui.horizontal_wrapped(|ui| {
            for (i, screen) in screens.iter().enumerate() {
                ui.selectable_value(
                    &mut self.screen,
                    Some(*screen),
                    format!("Display {}  {}", i + 1, screen.work.size()),
                );
            }
        });
        let Some(screen) = self.screen else {
            ui.label("Refresh to read available monitors.");
            return;
        };
        ui.label(p::small(
            t,
            "Select a zone to split it. Assign each window once. Empty zones are left alone.",
        ));
        ui.horizontal_wrapped(|ui| {
            ui.add(
                Slider::new(&mut self.split, 10..=90)
                    .suffix("%")
                    .text("First part"),
            );
            for (axis, label) in ["Split left/right", "Split top/bottom"]
                .into_iter()
                .enumerate()
            {
                let next = self.layout.split(self.selected, axis, self.split);
                if ui
                    .add_enabled(next.is_ok(), Button::new(label))
                    .on_disabled_hover_text("Limit: 12 zones, each at least 8% wide and tall.")
                    .clicked()
                    && let Ok(next) = next
                {
                    self.history.push(self.layout.clone());
                    self.layout = next;
                    self.assigned.push(None);
                }
            }
            if ui
                .add_enabled(!self.history.is_empty(), Button::new("Undo split"))
                .clicked()
                && let Some(prev) = self.history.pop()
            {
                self.layout = prev;
                self.assigned.pop();
                self.selected = self.selected.min(self.assigned.len() - 1);
            }
            if ui.button("Reset grid").clicked() {
                self.load(Layout::default());
            }
            ui.add(
                Slider::new(&mut self.layout.inset, 0..=32)
                    .suffix(" px")
                    .text("Inset"),
            );
        });
        let work = screen.work;
        let scale = (ui.available_width() / work.w as f32).min(224. / work.h as f32);
        let (map, _) =
            ui.allocate_exact_size(vec2(work.w as f32, work.h as f32) * scale, Sense::hover());
        for (i, assignment) in self.assigned.iter_mut().enumerate() {
            let bounds = self.layout.bounds(work, i);
            let label = windows
                .iter()
                .find(|w| Some(w.id) == *assignment)
                .map(|w| w.title.as_str())
                .unwrap_or("Unassigned");
            let r = Rect::from_min_size(
                map.min + vec2((bounds.x - work.x) as f32, (bounds.y - work.y) as f32) * scale,
                vec2(bounds.w as f32, bounds.h as f32) * scale,
            );
            let response = ui
                .interact(r, ui.id().with(("zone", i)), Sense::click())
                .on_hover_text(format!("Zone {}: {label} ({})", i + 1, bounds.size()));
            if response.clicked() {
                self.selected = i;
            }
            let color = if self.selected == i { t.accent } else { t.sub };
            ui.painter().rect(
                r,
                4,
                if response.hovered() || self.selected == i {
                    t.hover
                } else {
                    t.panel
                },
                Stroke::new(1_f32, color),
                StrokeKind::Inside,
            );
            ui.painter_at(r).text(
                r.center(),
                Align2::CENTER_CENTER,
                i + 1,
                p::bold(16.),
                color,
            );
        }
        for (i, assignment) in self.assigned.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.selected, i, format!("Zone {}", i + 1));
                ui.label(p::small(t, self.layout.bounds(work, i).size()));
                let label = windows
                    .iter()
                    .find(|w| Some(w.id) == *assignment)
                    .map(|w| w.title.as_str())
                    .unwrap_or(if assignment.is_some() {
                        "Window unavailable"
                    } else {
                        "Unassigned"
                    });
                ComboBox::from_id_salt(("assign", i))
                    .width((ui.available_width() - 14.).min(600.))
                    .selected_text(label)
                    .truncate()
                    .show_ui(ui, |ui| {
                        ui.selectable_value(assignment, None, "Unassigned");
                        for w in windows
                            .iter()
                            .filter(|w| w.state == crate::desktop::State::Normal)
                        {
                            ui.selectable_value(assignment, Some(w.id), &w.title);
                        }
                    });
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.assigned.iter().any(Option::is_some),
                    Button::new("Place assigned windows"),
                )
                .clicked()
            {
                let targets = self
                    .assigned
                    .iter()
                    .enumerate()
                    .filter_map(|(i, id)| Some(((*id)?, self.layout.bounds(work, i))))
                    .collect::<Vec<_>>();
                match session.arrange_group(screen, &targets, &mut self.undo) {
                    Ok(()) => shell.notice("Requested the previewed placements."),
                    Err(e) => shell.notice(e),
                }
            }
            if ui
                .add_enabled(!self.undo.is_empty(), Button::new("Undo layout"))
                .clicked()
            {
                match session.restore_group(&mut self.undo) {
                    Ok(()) => shell.notice("Previous positions requested."),
                    Err(e) => shell.notice(e),
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_splits_preserve_every_pixel_at_odd_sizes() {
        let mut grid = Layout::default()
            .split(0, 0, 33)
            .unwrap()
            .split(1, 1, 65)
            .unwrap();
        grid.inset = 0;
        let screen = Bounds {
            x: -1921,
            y: -20,
            w: 1921,
            h: 1041,
        };
        let [a, b, c] = [0, 1, 2].map(|i| grid.bounds(screen, i));
        assert_eq!(a.x + a.w, b.x);
        assert_eq!(b.y + b.h, c.y);
        assert_eq!(a.w * a.h + b.w * b.h + c.w * c.h, screen.w * screen.h);
        assert!(grid.split(0, 0, 10).is_err());
    }
    #[test]
    fn rejects_saved_overlap_even_when_area_adds_up() {
        let mut layout = Layout::default().split(0, 0, 50).unwrap();
        layout.cells[1] = layout.cells[0];
        assert!(layout.validate().is_err());
    }
}
