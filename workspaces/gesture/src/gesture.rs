use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

pub type Point = [f32; 2];
pub const MAX_SAMPLES: usize = 6;
const POINTS: usize = 48;
const MAX_BINDINGS: usize = 80;
const TIE: u8 = 6;

fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn bounds(points: &[Point]) -> (Point, f32) {
    let (mut lo, mut hi) = (points[0], points[0]);
    for p in points {
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    (
        [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5],
        (hi[0] - lo[0]).max(hi[1] - lo[1]),
    )
}

#[derive(Default)]
pub struct Stroke {
    pub points: Vec<Point>,
    overflow: bool,
}

impl Stroke {
    pub fn push(&mut self, p: Point) {
        if self.points.last().is_some_and(|&q| distance(p, q) < 1.5) {
            return;
        }
        if self.points.len() >= 2048 {
            self.overflow = true;
        } else {
            self.points.push(p);
        }
    }

    pub fn normalize(&self) -> Result<Shape, &'static str> {
        if self.points.len() < 2 || bounds(&self.points).1 < 24.0 {
            return Err("Too short. Draw a stroke at least 24 pixels across.");
        }
        let points = &self.points;
        let length = points.windows(2).map(|w| distance(w[0], w[1])).sum::<f32>();
        if self.overflow || !length.is_finite() || length > 10.0 * bounds(points).1 {
            return Err("Too complex. Try one shorter, smoother stroke.");
        }
        // Equal arc-length samples remove drawing speed, not direction or aspect ratio.
        let mut result = Vec::with_capacity(POINTS);
        let mut segment = 1;
        let mut start = 0.0;
        let mut span = distance(points[0], points[1]);
        for n in 0..POINTS {
            let at = length * n as f32 / (POINTS - 1) as f32;
            while at > start + span && segment + 1 < points.len() {
                start += span;
                segment += 1;
                span = distance(points[segment - 1], points[segment]);
            }
            let a = points[segment - 1];
            let b = points[segment];
            let t = ((at - start) / span).clamp(0.0, 1.0);
            result.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
        let (center, scale) = bounds(&result);
        for p in &mut result {
            p[0] = (p[0] - center[0]) / scale;
            p[1] = (p[1] - center[1]) / scale;
        }
        Ok(Shape(result))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shape(pub Vec<Point>);

impl Shape {
    fn valid(&self) -> bool {
        self.0.len() == POINTS
            && self.0.iter().flatten().all(|x| x.abs() <= 0.501)
            && (bounds(&self.0).1 - 1.).abs() < 0.002
    }

    fn similarity(&self, other: &Self) -> u8 {
        let mean = self
            .0
            .iter()
            .zip(&other.0)
            .map(|(&a, &b)| distance(a, b))
            .sum::<f32>()
            / POINTS as f32;
        let endpoints =
            distance(self.0[0], other.0[0]) + distance(self.0[POINTS - 1], other.0[POINTS - 1]);
        (100.0 - 100.0 * mean - 10.0 * endpoints)
            .clamp(0., 100.)
            .round() as u8
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button {
    #[default]
    Middle,
    Right,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Modifier {
    #[default]
    Control,
    Shift,
    Both,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trigger {
    pub button: Button,
    pub modifier: Modifier,
}

impl Trigger {
    pub fn label(self) -> String {
        let button = match self.button {
            Button::Middle => "Middle",
            Button::Right => "Right",
        };
        let modifier = match self.modifier {
            Modifier::Control => "Ctrl",
            Modifier::Shift => "Shift",
            Modifier::Both => "Ctrl + Shift",
        };
        format!("{modifier} + {button}")
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    #[default]
    Preview,
    Find,
    ZoomIn,
    ZoomOut,
    ResetZoom,
}

pub const SHORTCUT_APPS: &[&str] = &[
    "notepad.exe",
    "msedge.exe",
    "chrome.exe",
    "firefox.exe",
    "brave.exe",
    "vivaldi.exe",
    "opera.exe",
    "code.exe",
];

impl Action {
    pub const ALL: [Self; 5] = [
        Self::Preview,
        Self::Find,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ResetZoom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Preview => "Recognize only",
            Self::Find => "Find  ·  Ctrl+F",
            Self::ZoomIn => "Zoom in  ·  Ctrl++",
            Self::ZoomOut => "Zoom out  ·  Ctrl+−",
            Self::ResetZoom => "Reset zoom  ·  Ctrl+0",
        }
    }
}

pub fn supports_shortcuts(app: &str) -> bool {
    SHORTCUT_APPS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(app))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub name: String,
    pub app: String,
    pub enabled: bool,
    pub action: Action,
    pub samples: Vec<Shape>,
}

impl Default for Binding {
    fn default() -> Self {
        Self {
            name: String::new(),
            app: String::new(),
            enabled: true,
            action: Action::Preview,
            samples: Vec::new(),
        }
    }
}

impl Binding {
    pub fn scope(&self) -> &str {
        if self.app.is_empty() {
            "All apps"
        } else {
            &self.app
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.samples.is_empty()
            || self.samples.len() > MAX_SAMPLES
            || !self.samples.iter().all(Shape::valid)
        {
            return Err("Include between one and six valid examples.");
        }
        if self.name.trim().is_empty()
            || self.name.chars().count() > 48
            || self.name.contains(char::is_control)
        {
            return Err("Give this gesture a name (up to 48 characters).");
        }
        if !self.app.is_empty()
            && (self.app.len() > 255
                || self.app.len() <= 4
                || self.app.trim() != self.app
                || self
                    .app
                    .contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
                || self.app.contains(char::is_control)
                || !self.app.to_lowercase().ends_with(".exe"))
        {
            return Err("Use the executable name alone, such as notepad.exe.");
        }
        if self.action != Action::Preview && !supports_shortcuts(&self.app) {
            return Err("Shortcuts require a supported app, not an all-apps binding.");
        }
        Ok(())
    }

    fn score(&self, shape: &Shape) -> u8 {
        self.samples
            .iter()
            .map(|s| shape.similarity(s))
            .max()
            .unwrap_or(0)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    version: u8,
    pub trigger: Trigger,
    pub threshold: u8,
    pub bindings: Vec<Binding>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            trigger: Trigger::default(),
            threshold: 82,
            bindings: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    NoBindings,
    Weak(usize, u8),
    Ambiguous(usize, usize, u8),
    Match(usize, u8),
}

impl Outcome {
    pub fn score(self) -> u8 {
        match self {
            Self::NoBindings => 0,
            Self::Weak(_, s) | Self::Ambiguous(_, _, s) | Self::Match(_, s) => s,
        }
    }

    pub fn describe(self, settings: &Settings) -> String {
        let label = |i: usize| &settings.bindings[i].name;
        match self {
            Self::NoBindings => "No enabled gestures for this app".into(),
            Self::Weak(i, s) => format!("No match  ·  closest: {} ({s}%)", label(i)),
            Self::Ambiguous(i, j, s) => format!("Too close  ·  {} / {} ({s}%)", label(i), label(j)),
            Self::Match(i, s) => format!("{}  ·  {s}%", label(i)),
        }
    }
}

impl Settings {
    fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 || !(75..=96).contains(&self.threshold) {
            return Err("Unsupported settings version or match threshold.");
        }
        if self.bindings.len() > MAX_BINDINGS {
            return Err("The library holds up to 80 gestures.");
        }
        for (i, b) in self.bindings.iter().enumerate() {
            b.validate()?;
            if self.bindings[..i].iter().any(|other| {
                other.app.to_lowercase() == b.app.to_lowercase()
                    && other.name.to_lowercase() == b.name.to_lowercase()
            }) {
                return Err("That name is already used for this app.");
            }
        }
        Ok(())
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let settings: Self = serde_json::from_slice(bytes)?;
        settings.validate().map_err(io::Error::other)?;
        Ok(settings)
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
            Ok(meta) if meta.len() > 2_000_000 => {
                Err(io::Error::other("Settings file is too large."))
            }
            Ok(_) => Self::decode(&fs::read(path)?),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        self.validate().map_err(io::Error::other)?;
        pulse_ui::save(path, serde_json::to_vec(self)?)
    }

    pub fn recognize(&self, shape: &Shape, app: &str) -> Outcome {
        let app = app.to_lowercase();
        let mut ranked: Vec<_> = self
            .bindings
            .iter()
            .enumerate()
            .filter(|(_, b)| b.enabled && (b.app.is_empty() || b.app.to_lowercase() == app))
            .map(|(i, b)| (i, b.score(shape)))
            .collect();
        ranked.sort_by_key(|&(_, score)| std::cmp::Reverse(score));
        let Some(&(best, top)) = ranked.first() else {
            return Outcome::NoBindings;
        };
        if top < self.threshold {
            return Outcome::Weak(best, top);
        }
        // Only an app-specific match within the uncertainty band can override a global one.
        let scoped = ranked.iter().any(|&(i, s)| {
            !self.bindings[i].app.is_empty() && s >= self.threshold && top - s <= TIE
        });
        let mut choices = ranked
            .into_iter()
            .filter(|&(i, _)| self.bindings[i].app.is_empty() != scoped);
        let (first, score) = choices.next().unwrap();
        if let Some((second, s)) = choices.next()
            && score - s <= TIE
        {
            return Outcome::Ambiguous(first, second, score);
        }
        Outcome::Match(first, score)
    }

    pub fn shortcut(&self, outcome: Outcome, app: &str, armed: bool) -> Option<Action> {
        let Outcome::Match(i, _) = outcome else {
            return None;
        };
        let b = &self.bindings[i];
        (armed
            && b.enabled
            && b.action != Action::Preview
            && supports_shortcuts(app)
            && b.app.eq_ignore_ascii_case(app))
        .then_some(b.action)
    }

    pub fn warnings(&self, draft: &Binding, index: Option<usize>) -> Vec<String> {
        let mut warnings = Vec::new();
        for (i, b) in self.bindings.iter().enumerate() {
            if Some(i) == index || !b.enabled || !draft.enabled {
                continue;
            }
            let same = draft.app.to_lowercase() == b.app.to_lowercase();
            if !same && !draft.app.is_empty() && !b.app.is_empty() {
                continue;
            }
            let score = draft.samples.iter().map(|s| b.score(s)).max().unwrap_or(0);
            if score + TIE >= self.threshold {
                let reason = if same {
                    "Close matches won’t run."
                } else {
                    "App matches take priority in a tie."
                };
                warnings.push(format!(
                    "{} ({}, {score}% similar). {reason}",
                    b.name,
                    b.scope()
                ));
            }
        }
        warnings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(points: &[Point]) -> Shape {
        let mut stroke = Stroke::default();
        for &p in points {
            stroke.push(p);
        }
        stroke.normalize().unwrap()
    }

    fn binding(name: &str, app: &str) -> Binding {
        Binding {
            name: name.into(),
            app: app.into(),
            samples: vec![draw(&[[0., 0.], [0., 100.], [100., 100.]])],
            ..Default::default()
        }
    }

    #[test]
    fn speed_scale_and_translation_are_ignored_but_orientation_matters() {
        let settings = Settings {
            bindings: vec![binding("Elbow", "")],
            ..Default::default()
        };
        let noisy = draw(&[
            [-30., 10.],
            [-29., 15.],
            [-30., 16.],
            [-30., 60.],
            [10., 60.],
            [21., 59.],
        ]);
        assert!(matches!(
            settings.recognize(&noisy, "app.exe"),
            Outcome::Match(0, 90..)
        ));
        for shape in [
            draw(&[[100., 100.], [0., 100.], [0., 0.]]),
            draw(&[[0., 0.], [0., 100.], [-100., 100.]]),
            draw(&[[0., 0.], [100., 0.]]),
        ] {
            assert!(matches!(settings.recognize(&shape, ""), Outcome::Weak(..)));
        }
    }

    #[test]
    fn rejects_taps_and_scribbles() {
        let mut stroke = Stroke::default();
        for i in 0..10 {
            stroke.push([i as f32, 1.]);
        }
        assert!(stroke.normalize().is_err());
        for i in 0..20 {
            stroke.push([100. * (i % 2) as f32, 0.]);
        }
        assert!(stroke.normalize().is_err());
    }

    #[test]
    fn scope_ties_and_disabling_fail_closed_for_shortcuts() {
        let mut scoped = binding("Local", "notepad.exe");
        scoped.action = Action::Find;
        let shape = scoped.samples[0].clone();
        let mut s = Settings {
            bindings: vec![binding("Default", ""), scoped.clone()],
            ..Default::default()
        };
        assert_eq!(s.recognize(&shape, "other.exe"), Outcome::Match(0, 100));
        let outcome = s.recognize(&shape, "Notepad.EXE");
        assert_eq!(outcome, Outcome::Match(1, 100));
        assert_eq!(s.shortcut(outcome, "notepad.exe", false), None);
        assert_eq!(s.shortcut(outcome, "chrome.exe", true), None);
        assert_eq!(s.shortcut(outcome, "notepad.exe", true), Some(Action::Find));
        s.bindings.push(binding("Similar", "NOTEPAD.EXE"));
        let ambiguous = s.recognize(&shape, "notepad.exe");
        assert!(matches!(ambiguous, Outcome::Ambiguous(1, 2, _)));
        assert_eq!(s.shortcut(ambiguous, "notepad.exe", true), None);
        assert_eq!(s.warnings(&scoped, Some(1)).len(), 2);
        s.bindings[2].enabled = false;
        assert_eq!(s.recognize(&shape, "notepad.exe"), outcome);
        s.bindings[1].enabled = false;
        assert_eq!(s.recognize(&shape, "notepad.exe"), Outcome::Match(0, 100));
    }

    #[test]
    fn additional_examples_expand_only_the_selected_app() {
        let mut s = Settings {
            bindings: vec![binding("Local", "notepad.exe")],
            ..Default::default()
        };
        let other = draw(&[[0., 0.], [40., 0.], [40., 40.]]);
        assert!(matches!(
            s.recognize(&other, "notepad.exe"),
            Outcome::Weak(..)
        ));
        s.bindings[0].samples.push(other.clone());
        assert_eq!(s.recognize(&other, "NOTEPAD.exe"), Outcome::Match(0, 100));
        assert_eq!(s.recognize(&other, "unknown.exe"), Outcome::NoBindings);
        assert!(s.warnings(&binding("Other", "chrome.exe"), None).is_empty());
    }

    #[test]
    fn settings_round_trip_rejects_invalid_templates_and_unapproved_actions() {
        let mut s = Settings {
            bindings: vec![binding("Elbow", "notepad.exe")],
            ..Default::default()
        };
        s.bindings[0].action = Action::ZoomIn;
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(Settings::decode(json.as_bytes()).unwrap(), s);
        for altered in [
            json.replace("ZoomIn", "Run"),
            json.replace("notepad.exe", ""),
            json.replace("notepad.exe", "any.exe"),
            json.replace("\"version\":1", "\"version\":4"),
        ] {
            assert!(Settings::decode(altered.as_bytes()).is_err());
        }
        s.bindings[0].samples[0].0.pop();
        assert!(Settings::decode(&serde_json::to_vec(&s).unwrap()).is_err());
    }
}
