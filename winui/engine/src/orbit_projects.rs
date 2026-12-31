use super::{Window, desktop, field, host, name, pick, prepare, workflow};
use anyhow::{Context, Result, bail, ensure};
use rusty_powertoys_engine::orbit::{
    Assignments,
    favorites::Review,
    project::{self, Approval, Desktop, Display, Outcome, Plan, Slot, Target},
    restore,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Duration,
};

fn library(
    previous: Option<&project::Library>,
    edit: impl FnOnce(&mut project::Library) -> Result<bool>,
) -> Result<project::Library> {
    workflow::named("orbit-projects.dat", true, |items| {
        let validate = |data: &project::Library| {
            project::decode(&serde_json::to_vec(data)?).map_err(anyhow::Error::msg)
        };
        *items = validate(items)?;
        ensure!(
            previous.is_none_or(|saved| saved == items),
            "Workspaces changed on disk. Reload before continuing."
        );
        if !edit(items)? {
            return Ok(false);
        }
        *items = validate(items)?;
        Ok(true)
    })
}

fn selected(slots: &[Slot], ids: &[usize]) -> Result<Vec<Slot>> {
    ensure!(
        (1..=project::MAX_WINDOWS).contains(&ids.len())
            && ids.iter().collect::<BTreeSet<_>>().len() == ids.len(),
        "Select 1–64 different windows."
    );
    ids.iter()
        .map(|&id| slots.get(id).cloned().context("Refresh this capture."))
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Move {
    slot: usize,
    window: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    slot: usize,
    path: String,
}

fn choose(plan: &mut Plan, request: &Value) -> Result<()> {
    let moves: Vec<Move> = serde_json::from_value(request["moves"].clone())?;
    let opens: Vec<Open> = serde_json::from_value(request["opens"].clone())?;
    ensure!(
        !moves.is_empty() || !opens.is_empty(),
        "Choose at least one window."
    );
    let mut slots = BTreeSet::new();
    let mut windows = BTreeSet::new();
    for choice in &moves {
        let entry = plan
            .entries
            .get(choice.slot)
            .context("Unknown workspace slot.")?;
        ensure!(
            matches!(entry.target, Target::Reuse(_))
                && plan
                    .candidates
                    .get(choice.window)
                    .is_some_and(|w| w.here && w.key == entry.slot.image)
                && slots.insert(choice.slot)
                && windows.insert(choice.window),
            "Choose each existing window only once, from the same app and current desktop."
        );
    }
    for open in &opens {
        let entry = plan
            .entries
            .get(open.slot)
            .context("Unknown workspace slot.")?;
        ensure!(
            matches!(entry.target, Target::Missing)
                && slots.insert(open.slot)
                && plan.approved(&entry.slot.image).and_then(Path::to_str) == Some(&open.path),
            "Choose the exact missing .exe in the picker before restoring."
        );
    }
    // A suggestion, or approving another slot for the same .exe, isn't a choice.
    for (index, entry) in plan.entries.iter_mut().enumerate() {
        match entry.target {
            Target::Reuse(_) => entry.target = Target::Reuse(None),
            Target::Missing if !slots.contains(&index) => {
                entry.target = Target::Blocked("Not selected for launch.".into());
            }
            _ => {}
        }
    }
    for choice in moves {
        plan.assign(choice.slot, Some(choice.window));
    }
    Ok(())
}

pub(super) fn same_display(a: &Display, b: &Display) -> bool {
    a.id == b.id
        && a.name == b.name
        && a.origin == b.origin
        && a.work_origin == b.work_origin
        && a.size == b.size
}

fn verify_destinations(plan: &Plan, displays: &[Display]) -> Result<(), String> {
    for entry in &plan.entries {
        if !matches!(entry.target, Target::Reuse(Some(_)) | Target::Missing) {
            continue;
        }
        let reviewed = &entry.placement;
        let current = entry.slot.placement(displays)?;
        if !same_display(&reviewed.display, &current.display)
            || reviewed.bounds != current.bounds
            || reviewed.fallback != current.fallback
        {
            return Err("A destination display changed. Review the new positions first.".into());
        }
    }
    Ok(())
}

fn preview(plan: &Plan) -> Vec<Value> {
    plan.entries.iter().enumerate().map(|(slot, entry)| {
        let saved = &entry.slot;
        let target = &entry.placement;
        let choices = plan.candidates.iter().enumerate()
            .filter(|(_, w)| w.here && w.key == saved.image)
            .map(|(id,w)| json!({"id":id,"title":w.title,"pid":w.pid,"screen":w.screen,
                "minimized":w.minimized,"exact":w.title == saved.title && w.class == saved.class}))
            .collect::<Vec<_>>();
        let suggested = match entry.target { Target::Reuse(id) => id, _ => None };
        let blocked = match &entry.target { Target::Blocked(reason) => reason.as_str(), _ => "" };
        json!({"slot":slot,"title":saved.title,"image":saved.image,"app":saved.app(),
            "screen":target.display.name,"bounds":target.bounds,"state":target.state.label(),
            "fallback":target.fallback,"original":saved.screen,"choices":choices,"suggested":suggested,
            "missing":matches!(entry.target,Target::Missing),"blocked":blocked})
    }).collect()
}

struct Pending {
    host: u32,
    plan: Plan,
    approvals: BTreeMap<String, Review>,
}

#[derive(Default)]
pub(super) struct Projects {
    revision: u64,
    saved: Option<project::Library>,
    groups: Assignments,
    capture: Option<Vec<Slot>>,
    pending: Option<Pending>,
}

impl Projects {
    fn cancel(&mut self) {
        self.revision += 1;
        self.capture = None;
        self.pending = None;
    }

    pub(super) fn clear(&mut self) {
        self.cancel();
        self.saved = None;
        self.groups.clear();
    }

    fn current(&self, request: &Value) -> Result<&project::Library> {
        ensure!(
            request["revision"] == self.revision,
            "Review this workspace again."
        );
        self.saved.as_ref().context("Load saved workspaces first.")
    }

    fn list(&self) -> Result<Value> {
        let projects = self
            .saved
            .as_ref()
            .context("Load saved workspaces first.")?
            .iter()
            .map(|(name, slots)| {
                let apps = slots.iter().map(Slot::app).collect::<BTreeSet<_>>();
                json!({"name":name,"count":slots.len(),"apps":apps})
            })
            .collect::<Vec<_>>();
        let groups = self
            .groups
            .iter()
            .map(|(key, name)| json!({"key":key,"name":name}))
            .collect::<Vec<_>>();
        Ok(json!({"revision":self.revision,"projects":projects,"groups":groups}))
    }

    pub(super) fn group(&mut self, request: &Value, windows: &[Window]) -> Result<Value> {
        self.current(request)?;
        let key = field(request, "key")?;
        ensure!(
            !key.is_empty()
                && !key.contains(project::hidden)
                && (windows.iter().any(|w| w.key == key) || self.groups.contains_key(key)),
            "Choose a listed application or saved app group."
        );
        self.groups = workflow::named("orbit-groups.dat", true, |items| {
            ensure!(
                *items == self.groups,
                "App groups changed. Reload your workspaces."
            );
            if field(request, "name")?.trim().is_empty() {
                items
                    .remove(key)
                    .context("This app does not have a group.")?;
            } else {
                items.insert(key.to_owned(), name(request)?);
            }
            Ok(true)
        })?;
        self.revision += 1;
        self.list()
    }

    fn change(&mut self, request: &Value, remove: bool) -> Result<Value> {
        let previous = self.current(request)?;
        let name = name(request)?;
        let next = library(Some(previous), |items| {
            if remove {
                items
                    .remove(&name)
                    .context("Reload your saved workspaces.")?;
            } else {
                let slots = self
                    .capture
                    .as_ref()
                    .context("Capture the desktop first.")?;
                let ids: Vec<usize> = serde_json::from_value(request["ids"].clone())?;
                ensure!(
                    !items.contains_key(&name) || request["replace"] == true,
                    "Confirm replacing this workspace."
                );
                items.insert(name, selected(slots, &ids)?);
            }
            Ok(true)
        })?;
        self.saved = Some(next);
        self.cancel();
        self.list()
    }

    fn review(&mut self, request: &Value) -> Result<Value> {
        let host = host(request)?;
        let saved = self.current(request)?;
        let slots = saved
            .get(&name(request)?)
            .context("Reload your saved workspaces.")?;
        library(Some(saved), |_| Ok(false))?;
        let plan = desktop(host, None, |d| Plan::review(d, slots.clone()))?;
        self.cancel();
        let rows = preview(&plan);
        self.pending = Some(Pending {
            host,
            plan,
            approvals: BTreeMap::new(),
        });
        Ok(json!({"revision":self.revision,"rows":rows}))
    }

    fn approve(&mut self, request: &Value, revoke: bool) -> Result<Value> {
        let id: usize = serde_json::from_value(request["slot"].clone())?;
        let pending = self
            .pending
            .as_mut()
            .context("Review the workspace first.")?;
        let entry = pending
            .plan
            .entries
            .get(id)
            .context("Unknown workspace slot.")?;
        ensure!(
            matches!(entry.target, Target::Missing),
            "Only missing apps can be approved."
        );
        let image = entry.slot.image.clone();
        if revoke {
            pending.plan.revoke(&image);
            pending.approvals.remove(&image);
        } else {
            let Some(app) = pick(request, Some(&image))? else {
                return Ok(Value::Null);
            };
            let approval =
                Approval::selected(&image, app.path().to_owned()).map_err(anyhow::Error::msg)?;
            let review = prepare(app)?;
            pending.plan.approve(approval);
            pending.approvals.insert(image.clone(), review);
        }
        self.revision += 1;
        Ok(json!({"revision":self.revision,"path":pending.plan.approved(&image)}))
    }

    fn restore(&mut self, request: &Value) -> Result<Value> {
        let mut pending = self
            .pending
            .take()
            .context("Review this workspace first.")?;
        self.revision += 1;
        choose(&mut pending.plan, request)?;
        library(self.saved.as_ref(), |_| Ok(false))?;
        let report = desktop(pending.host, Some(&pending.approvals), |d| {
            verify_destinations(&pending.plan, &d.displays()?)?;
            pending.plan.restore(d, Duration::from_secs(8))
        })?;
        let rows = report
            .results
            .into_iter()
            .map(|(title, result)| {
                let (state, detail) = match result {
                    Outcome::Restored(s) => ("Restored", s),
                    Outcome::Skipped(s) => ("Skipped", s),
                    Outcome::Failed(s) => ("Not confirmed", s),
                };
                json!({"title":title,"state":state,"detail":detail})
            })
            .collect::<Vec<_>>();
        Ok(json!({"revision":self.revision,"started":report.started,"rows":rows}))
    }

    pub(super) fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        if op == "orbit.projects" {
            let saved = library(None, |_| Ok(false))?;
            let groups = workflow::named("orbit-groups.dat", true, |_| Ok(false))?;
            self.cancel();
            self.saved = Some(saved);
            self.groups = groups;
            return self.list();
        }
        self.current(request)?;
        match op {
            "orbit.capture" => {
                let capture = desktop(host(request)?, None, |d| restore::capture_here(d))?;
                self.cancel();
                let slots = capture
                    .slots
                    .iter()
                    .enumerate()
                    .map(|(id, slot)| {
                        json!({"slot":id,"title":slot.title,"app":slot.app(),"image":slot.image,
                        "screen":slot.screen,"bounds":slot.bounds,"state":slot.state.label(),
                        "group":self.groups.get(&slot.image)})
                    })
                    .collect::<Vec<_>>();
                self.capture = Some(capture.slots);
                Ok(json!({"revision":self.revision,"slots":slots,"skipped":capture.skipped}))
            }
            "orbit.saveProject" | "orbit.removeProject" => {
                self.change(request, op == "orbit.removeProject")
            }
            "orbit.review" => self.review(request),
            "orbit.approve" | "orbit.revoke" => self.approve(request, op == "orbit.revoke"),
            "orbit.restore" => self.restore(request),
            "orbit.cancelProject" => {
                self.cancel();
                self.list()
            }
            _ => bail!("Unknown workspace action."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project::{Bounds, Placement, State};
    use std::cell::RefCell;

    const PATH: &str = r"C:\Demo\Editor.exe";

    fn slot(title: &str) -> Slot {
        Slot {
            image: PATH.to_lowercase(),
            title: title.into(),
            class: "Demo".into(),
            monitor: "monitor-a".into(),
            screen: "First".into(),
            work_size: [1200, 800],
            bounds: Bounds {
                x: 10,
                y: 20,
                width: 600,
                height: 400,
            },
            state: State::Normal,
        }
    }

    fn window(handle: isize, title: &str) -> Window {
        Window {
            handle,
            pid: 4,
            title: title.into(),
            class: "Demo".into(),
            app: "Editor".into(),
            key: PATH.to_lowercase(),
            screen: "First".into(),
            desktop: "Here".into(),
            here: true,
            minimized: false,
            search: title.to_lowercase(),
        }
    }

    #[derive(Default)]
    struct Fake {
        windows: RefCell<Vec<Window>>,
        started: RefCell<Vec<String>>,
        moved: RefCell<Vec<isize>>,
    }

    impl Desktop for Fake {
        fn windows(&self) -> Result<Vec<Window>, String> {
            Ok(self.windows.borrow().clone())
        }
        fn displays(&self) -> Result<Vec<Display>, String> {
            Ok(vec![Display {
                id: "monitor-a".into(),
                name: "First".into(),
                primary: true,
                origin: [0, 0],
                work_origin: [0, 0],
                size: [1200, 800],
            }])
        }
        fn running(&self, _: &str) -> Result<bool, String> {
            Ok(false)
        }
        fn start(&self, approval: &Approval) -> Result<(), String> {
            self.started
                .borrow_mut()
                .push(approval.path().display().to_string());
            self.windows
                .borrow_mut()
                .extend([window(10, "A"), window(11, "B")]);
            Ok(())
        }
        fn place(&self, w: &Window, _: &Placement) -> Result<(), String> {
            self.moved.borrow_mut().push(w.handle);
            Ok(())
        }
    }

    #[test]
    fn only_distinct_captured_slots_and_current_desktop_windows_may_be_selected() {
        let mut slots = vec![slot("A"), slot("B")];
        assert_eq!(selected(&slots, &[1]).unwrap(), [slot("B")]);
        for ids in [&[][..], &[0, 0], &[2]] {
            assert!(selected(&slots, ids).is_err());
        }
        slots[0].monitor = "Missing".into();
        let desktop = Fake::default();
        let mut away = window(3, "A");
        away.here = false;
        desktop
            .windows
            .borrow_mut()
            .extend([window(1, "A"), window(2, "B"), away]);
        let mut plan = Plan::review(&desktop, slots).unwrap();
        let rows = preview(&plan);
        assert_eq!(rows[0]["fallback"], true);
        assert_eq!(rows[0]["choices"].as_array().unwrap().len(), 2);
        for moves in [
            json!([]),
            json!([{"slot":0,"window":2}]),
            json!([{"slot":0,"window":0},{"slot":1,"window":0}]),
            json!([{"slot":0,"window":1},{"slot":0,"window":0}]),
        ] {
            assert!(choose(&mut plan, &json!({"moves":moves,"opens":[]})).is_err());
        }
        choose(
            &mut plan,
            &json!({"moves":[{"slot":1,"window":1}],"opens":[]}),
        )
        .unwrap();
        let mut displays = desktop.displays().unwrap();
        verify_destinations(&plan, &displays).unwrap();
        displays[0].work_origin[0] += 1;
        assert!(verify_destinations(&plan, &displays).is_err());
        plan.restore(&desktop, Duration::ZERO).unwrap();
        assert_eq!(*desktop.moved.borrow(), [2]);
        assert!(desktop.started.borrow().is_empty());
    }

    #[test]
    fn approval_is_picker_only_and_does_not_opt_in_other_slots_of_the_same_app() {
        let desktop = Fake::default();
        let mut plan = Plan::review(&desktop, vec![slot("A"), slot("B")]).unwrap();
        let choice = json!({"moves":[],"opens":[{"slot":1,"path":PATH}]});
        assert!(choose(&mut plan, &choice).is_err());
        plan.approve(Approval::selected(&PATH.to_lowercase(), PATH.into()).unwrap());
        let mut changed = choice.clone();
        changed["opens"][0]["path"] = json!(r"C:\Other\Editor.exe");
        assert!(choose(&mut plan, &changed).is_err());
        choose(&mut plan, &choice).unwrap();
        assert!(desktop.started.borrow().is_empty());
        let report = plan.restore(&desktop, Duration::ZERO).unwrap();
        assert!(matches!(report.results[0].1, Outcome::Skipped(_)));
        assert_eq!(*desktop.started.borrow(), [PATH]);
        assert_eq!(*desktop.moved.borrow(), [11]);
    }
}
