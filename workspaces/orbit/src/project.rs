use crate::desktop::Window;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const MAX_WINDOWS: usize = 64;
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
pub type Library = BTreeMap<String, Vec<Slot>>;

pub fn decode(bytes: &[u8]) -> Result<Library, String> {
    if bytes.len() > MAX_BYTES {
        return Err("Saved projects exceed the 4 MB limit.".into());
    }
    let mut projects: Library = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    for (name, slots) in &mut projects {
        if name.trim().is_empty()
            || name.chars().count() > 48
            || name.contains(char::is_control)
            || slots.is_empty()
            || slots.len() > MAX_WINDOWS
        {
            return Err("Invalid project name or window count.".into());
        }
        for slot in slots {
            slot.image = slot.image.to_lowercase();
            if !slot.valid() {
                return Err(format!("Invalid saved window in {name}."));
            }
        }
    }
    Ok(projects)
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
pub enum State {
    Normal,
    Maximized,
    Minimized,
    MinimizedFromMaximized,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Maximized => "Maximized",
            Self::Minimized => "Minimized",
            Self::MinimizedFromMaximized => "Minimized from maximized",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub image: String,
    pub title: String,
    pub class: String,
    pub monitor: String,
    pub screen: String,
    pub work_size: [i32; 2],
    pub bounds: Bounds,
    pub state: State,
}

#[derive(Clone, Debug)]
pub struct Display {
    pub id: String,
    pub name: String,
    pub primary: bool,
    pub origin: [i32; 2],
    pub work_origin: [i32; 2],
    pub size: [i32; 2],
}

pub struct Placement {
    pub display: Display,
    pub bounds: Bounds,
    pub state: State,
    pub fallback: bool,
}

impl Slot {
    pub fn valid(&self) -> bool {
        let b = self.bounds;
        valid_image(&self.image)
            && [&self.title, &self.class, &self.monitor, &self.screen]
                .iter()
                .all(|s| !s.is_empty() && s.len() <= 4096 && !s.contains('\0'))
            && b.x.unsigned_abs() <= 131072
            && b.y.unsigned_abs() <= 131072
            && [self.work_size[0], self.work_size[1], b.width, b.height]
                .iter()
                .all(|v| (1..=131072).contains(v))
    }

    pub fn app(&self) -> &str {
        self.image.rsplit('\\').next().unwrap_or(&self.image)
    }

    pub fn placement(&self, displays: &[Display]) -> Result<Placement, String> {
        let display = displays
            .iter()
            .find(|d| d.id.eq_ignore_ascii_case(&self.monitor))
            .or_else(|| displays.iter().find(|d| d.primary))
            .or_else(|| displays.first())
            .ok_or("No usable display is connected.")?;
        if !self.valid() || display.size.iter().any(|&size| size <= 0) {
            return Err("Invalid window or display dimensions.".into());
        }
        let axis = |i: usize, offset: i32, length: i32| {
            let total = display.size[i];
            let scale = |n: i32| {
                (f64::from(n) * f64::from(total) / f64::from(self.work_size[i])).round() as i32
            };
            let size = scale(length).clamp(1, total);
            (scale(offset).clamp(0, total - size), size)
        };
        let (x, width) = axis(0, self.bounds.x, self.bounds.width);
        let (y, height) = axis(1, self.bounds.y, self.bounds.height);
        Ok(Placement {
            bounds: Bounds {
                x,
                y,
                width,
                height,
            },
            display: display.clone(),
            state: self.state,
            fallback: !display.id.eq_ignore_ascii_case(&self.monitor),
        })
    }
}

fn valid_image(path: &str) -> bool {
    let bytes = path.as_bytes();
    (8..=4096).contains(&bytes.len())
        && bytes[0].is_ascii_alphabetic()
        && &bytes[1..3] == b":\\"
        && path.to_ascii_lowercase().ends_with(".exe")
        && !path[3..].contains(['/', ':', '"', '?', '*', '|', '<', '>', '\u{202e}'])
        && !path.contains(char::is_control)
        && path[3..]
            .split('\\')
            .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
}

pub fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
        )
}

pub fn launchable(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or("").to_ascii_lowercase();
    valid_image(path)
        && !path.contains(hidden)
        && !name.contains(".exe ")
        && path[3..].split('\\').all(|component| {
            let stem = component
                .split('.')
                .next()
                .unwrap_or("")
                .trim_end()
                .to_ascii_lowercase();
            !matches!(
                stem.as_str(),
                "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
            ) && !stem
                .strip_prefix("com")
                .or_else(|| stem.strip_prefix("lpt"))
                .is_some_and(|n| {
                    matches!(
                        n,
                        "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
        })
        && !matches!(
            name.as_str(),
            "cmd.exe"
                | "powershell.exe"
                | "powershell_ise.exe"
                | "pwsh.exe"
                | "wsl.exe"
                | "wt.exe"
                | "windowsterminal.exe"
                | "bash.exe"
                | "sh.exe"
                | "node.exe"
                | "python.exe"
                | "pythonw.exe"
                | "python3.exe"
                | "py.exe"
                | "java.exe"
                | "javaw.exe"
                | "dotnet.exe"
                | "mshta.exe"
                | "wscript.exe"
                | "cscript.exe"
                | "rundll32.exe"
                | "regsvr32.exe"
                | "msbuild.exe"
                | "control.exe"
                | "msiexec.exe"
                | "dllhost.exe"
                | "explorer.exe"
                | "conhost.exe"
                | "applicationframehost.exe"
                | "orbit.exe"
        )
}

// Only a choice made in the local file picker can enter a restore request.
// Approvals are deliberately not part of the serializable project format.
pub struct Approval(PathBuf);

impl Approval {
    pub fn selected(expected: &str, picked: PathBuf) -> Result<Self, String> {
        let path = picked
            .to_str()
            .ok_or("Choose a local Windows application.")?;
        if !launchable(path) || path.to_lowercase() != expected {
            return Err(
                "Choose the exact saved .exe, not a shortcut, script or different app.".into(),
            );
        }
        Ok(Self(picked))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

pub trait Desktop {
    fn windows(&self) -> Result<Vec<Window>, String>;
    fn displays(&self) -> Result<Vec<Display>, String>;
    fn running(&self, image: &str) -> Result<bool, String>;
    fn start(&self, approval: &Approval) -> Result<(), String>;
    fn place(&self, window: &Window, placement: &Placement) -> Result<(), String>;
}

pub enum Target {
    Reuse(Option<usize>),
    Missing,
    Blocked(String),
}

pub struct Entry {
    pub slot: Slot,
    pub placement: Placement,
    pub target: Target,
}

pub struct Plan {
    pub entries: Vec<Entry>,
    pub candidates: Vec<Window>,
    approvals: BTreeMap<String, Approval>,
}

// Reserve exact document matches before considering changed titles. A single
// window must never satisfy two saved slots just because the executable matches.
fn bind(slots: &[&Slot], windows: &[Window], newly_started: bool) -> Vec<Option<usize>> {
    let mut used = vec![false; windows.len()];
    let mut result = vec![None; slots.len()];
    for rank in (u8::from(newly_started)..=3).rev() {
        for (index, slot) in slots.iter().enumerate() {
            if result[index].is_some() {
                continue;
            }
            if let Some((id, _)) = windows.iter().enumerate().find(|(i, w)| {
                !used[*i]
                    && w.here
                    && w.key == slot.image
                    && 2 * u8::from(w.title == slot.title) + u8::from(w.class == slot.class) == rank
            }) {
                used[id] = true;
                result[index] = Some(id);
            }
        }
    }
    result
}

impl Plan {
    pub fn review(desktop: &impl Desktop, slots: Vec<Slot>) -> Result<Self, String> {
        let displays = desktop.displays()?;
        let candidates = desktop.windows()?;
        let matches = bind(&slots.iter().collect::<Vec<_>>(), &candidates, false);
        let mut entries = Vec::new();
        for (slot, selected) in slots.into_iter().zip(matches) {
            let placement = slot.placement(&displays)?;
            let target = if candidates.iter().any(|w| w.here && w.key == slot.image) {
                Target::Reuse(selected)
            } else if candidates.iter().any(|w| w.key == slot.image) {
                Target::Blocked("Open on another desktop. Switch desktops and review again.".into())
            } else if !launchable(&slot.image) {
                Target::Blocked("Open this app manually, then review again.".into())
            } else {
                match desktop.running(&slot.image) {
                    Ok(false) => Target::Missing,
                    Ok(true) => Target::Blocked(
                        "Already running without a matching window. Open it and review again."
                            .into(),
                    ),
                    Err(e) => Target::Blocked(e),
                }
            };
            entries.push(Entry {
                slot,
                placement,
                target,
            });
        }
        Ok(Self {
            entries,
            candidates,
            approvals: BTreeMap::new(),
        })
    }

    pub fn assign(&mut self, index: usize, selected: Option<usize>) {
        if !matches!(self.entries[index].target, Target::Reuse(_)) {
            return;
        }
        if let Some(id) = selected {
            let Some(window) = self.candidates.get(id) else {
                return;
            };
            if !window.here || window.key != self.entries[index].slot.image {
                return;
            }
            for entry in &mut self.entries {
                if matches!(entry.target, Target::Reuse(Some(old)) if old == id) {
                    entry.target = Target::Reuse(None);
                }
            }
        }
        self.entries[index].target = Target::Reuse(selected);
    }

    pub fn approve(&mut self, approval: Approval) {
        let image = approval.path().to_string_lossy().to_lowercase();
        if self
            .entries
            .iter()
            .any(|e| e.slot.image == image && matches!(e.target, Target::Missing))
        {
            self.approvals.insert(image, approval);
        }
    }

    pub fn revoke(&mut self, image: &str) {
        self.approvals.remove(image);
    }

    pub fn approved(&self, image: &str) -> Option<&Path> {
        self.approvals.get(image).map(Approval::path)
    }

    pub fn counts(&self) -> (usize, usize) {
        let moves = self
            .entries
            .iter()
            .filter(|e| matches!(e.target, Target::Reuse(Some(_))))
            .count();
        (moves, self.approvals.len())
    }

    pub fn restore(self, desktop: &impl Desktop, timeout: Duration) -> Result<Report, String> {
        let live = desktop.windows()?;
        let displays = desktop.displays()?;
        if displays.is_empty() {
            return Err("No display available. Reconnect one and review again.".into());
        }
        let mut launches = BTreeMap::new();
        let mut results = Vec::new();
        let mut waiting = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            let slot = &entry.slot;
            let outcome = match &entry.target {
                Target::Blocked(reason) => Outcome::Skipped(reason.clone()),
                Target::Reuse(None) => Outcome::Skipped("No window selected.".into()),
                Target::Reuse(Some(id)) => {
                    let old = &self.candidates[*id];
                    match live.iter().find(|w| {
                        w.here
                            && w.handle == old.handle
                            && w.pid == old.pid
                            && w.key == slot.image
                            && w.class == old.class
                            && w.title == old.title
                    }) {
                        Some(window) => place(desktop, slot, window, &displays),
                        None => Outcome::Failed(
                            "The reviewed window changed or closed. Review again.".into(),
                        ),
                    }
                }
                Target::Missing => match self.approvals.get(&slot.image) {
                    None => Outcome::Skipped("Missing app not approved.".into()),
                    Some(approval) => {
                        let launch = launches.entry(&slot.image).or_insert_with(|| {
                            if live.iter().any(|w| w.key == slot.image)
                                || desktop.running(&slot.image)?
                            {
                                return Err(
                                    "Already running since preview. Review again.".to_owned()
                                );
                            }
                            desktop.start(approval)
                        });
                        match launch {
                            Err(e) => Outcome::Failed(e.clone()),
                            Ok(()) => {
                                waiting.push(index);
                                Outcome::Failed("Started once, but no matching window appeared. Open it and review again.".into())
                            }
                        }
                    }
                },
            };
            results.push((format!("{}   /   {}", slot.app(), slot.title), outcome));
        }
        if !waiting.is_empty() {
            let slots: Vec<_> = waiting.iter().map(|&i| &self.entries[i].slot).collect();
            let deadline = Instant::now() + timeout;
            loop {
                let windows = match desktop.windows() {
                    Ok(windows) => windows,
                    Err(error) => {
                        for &index in &waiting {
                            results[index].1 = Outcome::Failed(error.clone());
                        }
                        break;
                    }
                };
                let matches = bind(&slots, &windows, true);
                if matches.iter().all(Option::is_some) || Instant::now() >= deadline {
                    for ((slot, &index), matched) in slots.iter().zip(&waiting).zip(matches) {
                        if let Some(id) = matched {
                            results[index].1 = place(desktop, slot, &windows[id], &displays);
                        }
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        Ok(Report {
            started: launches.values().filter(|r| r.is_ok()).count(),
            results,
        })
    }
}

fn place(desktop: &impl Desktop, slot: &Slot, window: &Window, displays: &[Display]) -> Outcome {
    match slot.placement(displays).and_then(|p| {
        desktop.place(window, &p)?;
        Ok(p)
    }) {
        Ok(p) => Outcome::Restored(format!(
            "{}   /   {}{}",
            p.state.label(),
            p.display.name,
            if p.fallback {
                " (saved display missing)"
            } else {
                ""
            }
        )),
        Err(e) => Outcome::Failed(e),
    }
}

pub struct Report {
    pub started: usize,
    pub results: Vec<(String, Outcome)>,
}

pub enum Outcome {
    Restored(String),
    Skipped(String),
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    const EDITOR: &str = r"c:\demo tools\editor.exe";
    const PICKED: &str = r"C:\Demo Tools\Editor.exe";

    fn slot(title: &str) -> Slot {
        Slot {
            image: EDITOR.into(),
            title: title.into(),
            class: "Editor".into(),
            monitor: "external".into(),
            screen: "Display 2".into(),
            work_size: [1600, 1000],
            bounds: Bounds {
                x: 200,
                y: 100,
                width: 800,
                height: 500,
            },
            state: State::Normal,
        }
    }

    fn display() -> Display {
        Display {
            id: "panel".into(),
            name: "Display 1".into(),
            primary: true,
            origin: [0, 0],
            work_origin: [0, 0],
            size: [800, 600],
        }
    }

    fn window(handle: isize, title: &str) -> Window {
        Window {
            handle,
            pid: 7,
            title: title.into(),
            class: "Editor".into(),
            app: "Editor".into(),
            key: EDITOR.into(),
            screen: "Display 1".into(),
            desktop: "This desktop".into(),
            here: true,
            minimized: false,
            search: String::new(),
        }
    }

    #[derive(Default)]
    struct Fixture {
        live: RefCell<Vec<Window>>,
        busy: Cell<bool>,
        newly_opened: Vec<Window>,
        starts: RefCell<Vec<PathBuf>>,
        moves: RefCell<Vec<(isize, State)>>,
        deny: Option<isize>,
    }

    impl Desktop for Fixture {
        fn windows(&self) -> Result<Vec<Window>, String> {
            Ok(self.live.borrow().clone())
        }

        fn displays(&self) -> Result<Vec<Display>, String> {
            Ok(vec![display()])
        }

        fn running(&self, _: &str) -> Result<bool, String> {
            Ok(self.busy.get())
        }

        fn start(&self, approval: &Approval) -> Result<(), String> {
            self.starts.borrow_mut().push(approval.path().to_owned());
            self.live.borrow_mut().extend(self.newly_opened.clone());
            Ok(())
        }

        fn place(&self, window: &Window, placement: &Placement) -> Result<(), String> {
            if self.deny == Some(window.handle) {
                return Err("Denied".into());
            }
            self.moves
                .borrow_mut()
                .push((window.handle, placement.state));
            Ok(())
        }
    }

    #[test]
    fn saved_projects_round_trip_without_accepting_commands_or_launch_consent() {
        let library = Library::from([("Studio".into(), vec![slot("Design")])]);
        let bytes = serde_json::to_vec(&library).unwrap();
        assert_eq!(decode(&bytes).unwrap(), library);
        for field in ["command", "arguments", "approved"] {
            let mut data = serde_json::to_value(&library).unwrap();
            data["Studio"][0][field] = true.into();
            assert!(decode(&serde_json::to_vec(&data).unwrap()).is_err());
        }
        for path in [
            r"\\host\tools\editor.exe",
            r"editor.exe",
            r"c:\tools\..\cmd.exe",
            r"c:\app.exe:other.exe",
            r"c:\app.exe /parameter",
            r"c:\tools\script.bat",
            r"c:\windows\system32\cmd.exe",
        ] {
            assert!(Approval::selected(path, path.into()).is_err());
        }
        assert!(Approval::selected(EDITOR, r"C:\Elsewhere\Editor.exe".into()).is_err());
        let mut bad = serde_json::to_value(&library).unwrap();
        bad["Studio"][0]["work_size"][0] = 0.into();
        assert!(decode(&serde_json::to_vec(&bad).unwrap()).is_err());
    }

    #[test]
    fn placement_tracks_monitor_identity_then_scales_and_clamps_to_primary() {
        let mut slot = slot("Design");
        let mut external = display();
        external.primary = false;
        external.id = "EXTERNAL".into();
        external.name = "Display 3".into();
        external.size = slot.work_size;
        let matched = slot.placement(&[display(), external]).unwrap();
        assert_eq!(matched.display.name, "Display 3");
        assert_eq!(matched.bounds, slot.bounds);
        assert!(!matched.fallback);
        let replacement = slot.placement(&[display()]).unwrap();
        assert!(replacement.fallback);
        assert_eq!(
            replacement.bounds,
            Bounds {
                x: 100,
                y: 60,
                width: 400,
                height: 300
            }
        );
        slot.bounds = Bounds {
            x: -400,
            y: 980,
            width: 2000,
            height: 300,
        };
        assert_eq!(
            slot.placement(&[display()]).unwrap().bounds,
            Bounds {
                x: 0,
                y: 420,
                width: 800,
                height: 180
            }
        );
        assert!(slot.placement(&[]).is_err());
    }

    #[test]
    fn reserves_exact_titles_and_never_assigns_one_window_twice() {
        let desktop = Fixture::default();
        let mut b = window(10, "B");
        b.minimized = true;
        desktop.live.borrow_mut().extend([b, window(11, "Changed")]);
        let mut a = slot("A");
        a.state = State::Minimized;
        let mut c = slot("C");
        c.state = State::Maximized;
        let mut plan = Plan::review(&desktop, vec![a, slot("B"), c]).unwrap();
        assert!(matches!(plan.entries[1].target, Target::Reuse(Some(0))));
        assert!(matches!(plan.entries[2].target, Target::Reuse(None)));
        plan.assign(2, Some(1));
        plan.approve(Approval::selected(EDITOR, PICKED.into()).unwrap());
        assert_eq!(plan.counts(), (2, 0));
        assert!(desktop.moves.borrow().is_empty());
        let report = plan.restore(&desktop, Duration::ZERO).unwrap();
        assert!(matches!(report.results[0].1, Outcome::Skipped(_)));
        assert_eq!(
            *desktop.moves.borrow(),
            [(10, State::Normal), (11, State::Maximized)]
        );
        assert!(desktop.starts.borrow().is_empty());
    }

    #[test]
    fn launches_only_the_picked_app_once_and_reports_missing_extra_windows() {
        let desktop = Fixture {
            newly_opened: vec![window(42, "B")],
            ..Fixture::default()
        };
        let mut other = slot("Notes");
        other.image = r"c:\demo tools\notes.exe".into();
        let mut plan = Plan::review(&desktop, vec![slot("A"), slot("B"), other]).unwrap();
        assert_eq!(plan.counts(), (0, 0));
        plan.approve(Approval::selected(EDITOR, PICKED.into()).unwrap());
        assert!(desktop.starts.borrow().is_empty());
        let report = plan.restore(&desktop, Duration::ZERO).unwrap();
        assert_eq!(*desktop.starts.borrow(), [PathBuf::from(PICKED)]);
        assert_eq!(*desktop.moves.borrow(), [(42, State::Normal)]);
        assert!(matches!(report.results[0].1, Outcome::Failed(_)));
        assert!(matches!(report.results[1].1, Outcome::Restored(_)));
        assert!(matches!(report.results[2].1, Outcome::Skipped(_)));
    }

    #[test]
    fn background_instances_and_last_second_starts_block_duplicates() {
        let desktop = Fixture::default();
        let mut plan = Plan::review(&desktop, vec![slot("A")]).unwrap();
        plan.approve(Approval::selected(EDITOR, PICKED.into()).unwrap());
        desktop.busy.set(true);
        let report = plan.restore(&desktop, Duration::ZERO).unwrap();
        assert!(matches!(report.results[0].1, Outcome::Failed(_)));
        let mut second = Plan::review(&desktop, vec![slot("A")]).unwrap();
        second.approve(Approval::selected(EDITOR, PICKED.into()).unwrap());
        assert!(matches!(second.entries[0].target, Target::Blocked(_)));
        assert_eq!(second.counts(), (0, 0));
        assert!(desktop.starts.borrow().is_empty());
    }

    #[test]
    fn closed_or_inaccessible_windows_do_not_retarget_or_abort_other_placements() {
        let desktop = Fixture {
            deny: Some(2),
            ..Fixture::default()
        };
        desktop
            .live
            .borrow_mut()
            .extend([window(1, "A"), window(2, "B"), window(3, "C")]);
        let plan = Plan::review(&desktop, vec![slot("A"), slot("B"), slot("C")]).unwrap();
        desktop.live.borrow_mut()[0].pid += 1;
        let report = plan.restore(&desktop, Duration::ZERO).unwrap();
        assert!(matches!(report.results[0].1, Outcome::Failed(_)));
        assert!(matches!(report.results[1].1, Outcome::Failed(_)));
        assert_eq!(*desktop.moves.borrow(), [(3, State::Normal)]);
        assert!(desktop.starts.borrow().is_empty());
    }
}
