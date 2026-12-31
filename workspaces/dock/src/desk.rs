use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn valid(self) -> bool {
        self.x.unsigned_abs() < 1_000_000
            && self.y.unsigned_abs() < 1_000_000
            && (1..=1_000_000).contains(&self.w)
            && (1..=1_000_000).contains(&self.h)
    }

    // Window coordinates are local to the workspace, not the virtual desktop.
    fn fitted(self, source: Self, dest: Self) -> Self {
        let axis = |offset: i32, size: i32, old: i32, new: i32| {
            let scale = |v| (f64::from(v) * f64::from(new) / f64::from(old)).round() as i32;
            let length = scale(size).clamp(1, new);
            (scale(offset).clamp(0, new - length), length)
        };
        let (x, w) = axis(self.x, self.w, source.w, dest.w);
        let (y, h) = axis(self.y, self.h, source.h, dest.h);
        Self { x, y, w, h }
    }

    fn close(self, other: Self) -> bool {
        self.x.abs_diff(other.x) <= 3
            && self.y.abs_diff(other.y) <= 3
            && self.w.abs_diff(other.w) <= 3
            && self.h.abs_diff(other.h) <= 3
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Display {
    pub id: String,
    pub name: String,
    pub bounds: Rect,
    pub work: Rect,
    pub primary: bool,
}

impl Display {
    pub fn identified(&self) -> bool {
        !self.id.starts_with("port:")
    }

    pub fn label(&self) -> String {
        let r = self.bounds;
        let role = if self.primary { " · primary" } else { "" };
        format!("{} · {}×{} at {}, {}{role}", self.name, r.w, r.h, r.x, r.y)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum State {
    Normal,
    Maximized,
    Minimized,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Window {
    pub path: String,
    pub class: String,
    pub title: String,
    pub display: String,
    pub rect: Rect,
    pub state: State,
    #[serde(skip)]
    pub handle: isize,
    #[serde(skip)]
    pub pid: u32,
}

impl Window {
    pub fn app(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or(&self.path)
    }

    pub fn position(&self, desk: &Desk) -> String {
        let n = desk
            .displays
            .iter()
            .position(|m| m.id == self.display)
            .map_or(0, |i| i + 1);
        let r = self.rect;
        format!(
            "Display {n} · {:?} · {}×{} at {}, {}",
            self.state, r.w, r.h, r.x, r.y
        )
    }

    pub fn in_place(&self, target: &Self) -> bool {
        self.display == target.display && self.state == target.state && self.rect.close(target.rect)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub output: bool,
    pub roles: Vec<String>,
    pub level: Option<u8>,
    pub muted: Option<bool>,
}

impl Endpoint {
    pub fn status(&self) -> String {
        let mut parts = vec![if self.output { "Output" } else { "Input" }.to_owned()];
        if self.output {
            parts.push(
                self.level
                    .map_or_else(|| "level unavailable".into(), |v| format!("{v}%")),
            );
            if self.muted == Some(true) {
                parts.push("muted".into());
            }
        }
        if !self.roles.is_empty() {
            parts.push(format!("default: {}", self.roles.join(", ")));
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Peripheral {
    pub id: String,
    pub name: String,
    pub class: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Desk {
    pub time: String,
    pub displays: Vec<Display>,
    pub windows: Vec<Window>,
    pub audio: Option<Vec<Endpoint>>,
    pub devices: Option<Vec<Peripheral>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Snapshot {
    pub name: String,
    pub desk: Desk,
}

impl Desk {
    pub fn display(&self, id: &str) -> Option<&Display> {
        self.displays.iter().find(|m| m.id == id)
    }

    pub fn validate(&self) -> Result<()> {
        let mut ids = BTreeSet::new();
        ensure!(!self.displays.is_empty(), "No displays available.");
        for m in &self.displays {
            ensure!(
                m.bounds.valid() && m.work.valid() && !m.id.is_empty() && ids.insert(&m.id),
                "Invalid or duplicate display: {}",
                m.name
            );
        }
        for w in &self.windows {
            ensure!(
                w.rect.valid()
                    && !w.path.is_empty()
                    && !w.class.is_empty()
                    && !w.title.is_empty()
                    && self.display(&w.display).is_some(),
                "Invalid window placement."
            );
        }
        for a in self.audio.iter().flatten() {
            ensure!(
                !a.id.is_empty() && ids.insert(&a.id) && a.level.is_none_or(|v| v <= 100),
                "Invalid audio endpoint."
            );
        }
        Ok(())
    }

    // A failed inventory is unknown, not evidence of disconnected devices.
    fn common_inventory<'a>(&'a self, other: &Desk) -> BTreeMap<&'a str, &'a str> {
        let mut inventory = BTreeMap::new();
        for m in self.displays.iter().filter(|m| m.identified()) {
            inventory.insert(m.id.as_str(), m.name.as_str());
        }
        if other.audio.is_some() {
            for a in self.audio.iter().flatten() {
                inventory.insert(&a.id, &a.name);
            }
        }
        if other.devices.is_some() {
            for p in self.devices.iter().flatten() {
                inventory.insert(&p.id, &p.name);
            }
        }
        inventory
    }

    pub fn presence(&self, live: &Desk) -> String {
        let saved = self.common_inventory(live);
        let current = live.common_inventory(self);
        let count = saved.keys().filter(|id| current.contains_key(**id)).count();
        format!(
            "{count}/{} saved IDs present · {} extra",
            saved.len(),
            current.len() - count
        )
    }
}

pub fn connections(before: &Desk, after: &Desk, snapshots: &[Snapshot]) -> Vec<String> {
    let old = before.common_inventory(after);
    let new = after.common_inventory(before);
    let mut events = vec![];
    for (id, name) in &new {
        if !old.contains_key(id) {
            let context = snapshots
                .iter()
                .find(|s| s.desk.common_inventory(after).contains_key(id));
            events.push(match context {
                Some(s) => format!("{name} is back · saved in {}", s.name),
                None => format!("{name} appeared"),
            });
        }
    }
    for (id, name) in old {
        if !new.contains_key(id) {
            events.push(format!("{name} is no longer present"));
        }
    }
    events
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Place {
        before: Box<Window>,
        target: Box<Window>,
    },
    Level {
        before: Endpoint,
        value: u8,
    },
}

impl Change {
    pub fn name(&self) -> &str {
        match self {
            Self::Place { before, .. } => &before.title,
            Self::Level { before, .. } => &before.name,
        }
    }

    pub fn confirmed(&self, desk: &Desk) -> bool {
        match self {
            Self::Place { target, .. } => desk.windows.iter().any(|w| {
                w.handle == target.handle
                    && w.pid == target.pid
                    && w.path == target.path
                    && w.class == target.class
                    && w.in_place(target)
            }),
            Self::Level { before, value } => desk
                .audio
                .iter()
                .flatten()
                .any(|a| a.id == before.id && a.output && a.level == Some(*value)),
        }
    }
}

#[derive(Clone)]
pub struct Difference {
    pub label: String,
    pub detail: String,
    pub action: Option<Change>,
    pub selected: bool,
}

impl Difference {
    fn note(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
            action: None,
            selected: false,
        }
    }
}

fn matched<'a>(
    w: &Window,
    original: &Desk,
    live: &'a Desk,
    undo: bool,
) -> Result<(&'a Window, bool), &'static str> {
    let same_app = |v: &&Window| v.path.eq_ignore_ascii_case(&w.path) && v.class == w.class;
    let saved: Vec<_> = original.windows.iter().filter(same_app).collect();
    let current: Vec<_> = live.windows.iter().filter(same_app).collect();
    let mut same_title = current.iter().copied().filter(|v| v.title == w.title);
    if let Some(found) = same_title.next()
        && same_title.next().is_none()
        && saved.iter().filter(|v| v.title == w.title).count() == 1
    {
        return Ok((found, true));
    }
    if current.is_empty() {
        Err("Not open or accessible. Open this window and scan again.")
    } else if saved.len() == 1 && current.len() == 1 && !undo {
        Ok((current[0], false))
    } else {
        Err("No unique title match. Reopen the saved document or distinguish duplicate titles.")
    }
}

fn window_difference(
    saved: &Desk,
    live: &Desk,
    w: &Window,
    fallback: Option<&str>,
    undo: bool,
) -> Option<Difference> {
    let label = format!("{} · {}", w.app(), w.title);
    let (now, exact) = match matched(w, saved, live, undo) {
        Ok(pair) => pair,
        Err(reason) => return Some(Difference::note(label, reason)),
    };
    if now.state == State::Minimized || w.state == State::Minimized {
        return (!now.in_place(w)).then(|| {
            Difference::note(
                label,
                "Minimized windows stay untouched. Restore the window manually and rescan.",
            )
        });
    }
    let source = saved.display(&w.display)?;
    let original = live.display(&w.display).filter(|m| m.identified());
    let Some(dest) = original.or_else(|| fallback.and_then(|id| live.display(id))) else {
        return Some(Difference::note(
            label,
            format!(
                "{} is missing or unverified. Reconnect it or choose a fallback display.",
                source.name
            ),
        ));
    };
    if dest.id == w.display
        && now.in_place(w)
        && source.work.w == dest.work.w
        && source.work.h == dest.work.h
    {
        return None;
    }
    let mut target = now.clone();
    target.rect = w.rect.fitted(source.work, dest.work);
    target.display.clone_from(&dest.id);
    target.state = w.state;
    if target.in_place(now) {
        return None;
    }
    let mut detail = format!("{}  →  {}", now.position(live), target.position(live));
    if original.is_none() {
        detail.push_str(&format!(
            "\nFallback: {} instead of {}",
            dest.name, source.name
        ));
    }
    if !exact {
        detail.push_str(&format!(
            "\nDifferent title. Check the only open match: {}",
            now.title
        ));
    }
    Some(Difference {
        label,
        detail,
        action: Some(Change::Place {
            before: Box::new(now.clone()),
            target: Box::new(target),
        }),
        selected: exact && original.is_some(),
    })
}

/// No automatic default-device switch, display-mode adjustment or hardware reconnection.
pub fn differences(
    saved: &Desk,
    live: &Desk,
    fallback: Option<&str>,
    undo: bool,
) -> Vec<Difference> {
    let mut rows: Vec<_> = saved
        .windows
        .iter()
        .filter_map(|w| window_difference(saved, live, w, fallback, undo))
        .collect();
    if let (Some(wanted), Some(active)) = (&saved.audio, &live.audio) {
        for a in wanted {
            let Some(now) = active.iter().find(|v| v.id == a.id && v.output == a.output) else {
                rows.push(Difference::note(&a.name, "Audio endpoint unavailable. Reconnect or enable it in Windows Sound, then rescan."));
                continue;
            };
            if a.output
                && let (Some(value), Some(level)) = (a.level, now.level)
                && value != level
            {
                let warning = if value > level {
                    " · increases volume"
                } else {
                    ""
                };
                rows.push(Difference {
                    label: format!("Playback · {}", a.name),
                    detail: format!("{level}%  →  {value}%{warning} · mute stays unchanged"),
                    action: Some(Change::Level {
                        before: now.clone(),
                        value,
                    }),
                    selected: false,
                });
            }
            if !undo
                && (a.roles != now.roles
                    || a.muted != now.muted
                    || a.level.is_some() != now.level.is_some())
            {
                rows.push(Difference::note(
                    &a.name,
                    format!(
                        "Saved: {}\nNow: {}\nReview default routes or mute in Windows Sound.",
                        a.status(),
                        now.status()
                    ),
                ));
            }
        }
    } else if saved.audio.is_some() {
        rows.push(Difference::note(
            "Audio not checked",
            "Inventory unavailable. Rescan to compare audio.",
        ));
    } else if !undo {
        rows.push(Difference::note(
            "No saved audio inventory",
            "Audio could not be read when this snapshot was taken.",
        ));
    }
    for m in &saved.displays {
        if !m.identified() {
            rows.push(Difference::note(
                &m.name,
                "Only a port was reported. Explicitly choose a fallback for its windows.",
            ));
        } else if let Some(now) = live.display(&m.id) {
            if now != m && !undo {
                rows.push(Difference::note(&m.name, format!("Saved: {}\nNow: {}\nReview the arrangement or work area in Windows Display settings.", m.label(), now.label())));
            }
        } else {
            rows.push(Difference::note(&m.name, "Display unavailable. Reconnect it and rescan, or choose a fallback for its windows."));
        }
    }
    if !undo {
        let current = live.common_inventory(saved);
        let previous = saved.common_inventory(live);
        if saved.devices.is_none() {
            rows.push(Difference::note(
                "No saved peripheral inventory",
                "Peripherals could not be read when this snapshot was taken.",
            ));
        } else if live.devices.is_none() {
            rows.push(Difference::note(
                "Peripherals not checked",
                "Inventory unavailable. Rescan to compare devices.",
            ));
        } else {
            for p in saved.devices.iter().flatten() {
                if !current.contains_key(p.id.as_str()) {
                    rows.push(Difference::note(
                        &p.name,
                        format!(
                            "{} not present. Check its connection or port, then rescan.\n{}",
                            p.class, p.id
                        ),
                    ));
                }
            }
        }
        for (id, name) in current {
            if !previous.contains_key(id) {
                rows.push(Difference::note(
                    name,
                    format!("Additional hardware · left unchanged\n{id}"),
                ));
            }
        }
    }
    rows
}
