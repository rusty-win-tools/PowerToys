use super::{checked_name, confirmed, field, files, images, requested, workflow};
use anyhow::{Context, Result, bail, ensure};
use rusty_powertoys_engine::{
    apply::{self, Wallpaper},
    desk::{self, Desk, Difference},
    dock, pictures,
    restore::{self, Machine},
    scene::{self, Scene, Status},
    wallpaper,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const DESKS: &str = "desk-profiles.bin";
const RECOVERY: &str = "desk-restore.bin";
const SCENES: &str = "appearance.bin";

fn summarize(desk: &Desk) -> String {
    let mut lines = vec![desk.time.clone()];
    lines.extend(desk.displays.iter().map(|d| d.label()));
    lines.extend(
        desk.windows
            .iter()
            .map(|w| format!("{} · {} · {}", w.app(), w.title, w.position(desk))),
    );
    lines.extend(
        desk.audio
            .iter()
            .flatten()
            .map(|d| format!("{} · {}", d.name, d.status())),
    );
    lines.extend(
        desk.devices
            .iter()
            .flatten()
            .map(|d| format!("{} · {}", d.class, d.name)),
    );
    lines.join("\r\n")
}

#[derive(Default)]
pub struct Desks {
    live: Option<Desk>,
    review: Vec<Difference>,
    ticket: u64,
    host: u32,
}

impl Desks {
    fn inspect(&mut self, request: &Value) -> Result<Value> {
        requested(request)?;
        let host: u32 = serde_json::from_value(request["host"].clone())?;
        ensure!(host != 0, "Choose a window first.");
        let mut scan = dock::Desktop.scan()?;
        scan.desk.windows.retain(|w| w.pid != host);
        scan.desk.validate()?;
        self.review.clear();
        self.ticket += 1;
        self.host = host;
        let info = summarize(&scan.desk);
        let displays = scan
            .desk
            .displays
            .iter()
            .map(|d| d.label())
            .collect::<Vec<_>>();
        self.live = Some(scan.desk);
        Ok(json!({"info":info,"displays":displays,"warnings":scan.warnings,"ticket":self.ticket}))
    }

    fn compare(&mut self, request: &Value) -> Result<Value> {
        requested(request)?;
        ensure!(
            request["ticket"] == self.ticket,
            "Inspect and review this desktop again."
        );
        let now = self
            .live
            .as_ref()
            .context("Inspect the current desktop first.")?;
        let undo = request["recovery"] == true;
        let (file, name) = if undo {
            (RECOVERY, "previous".to_owned())
        } else {
            (DESKS, checked_name(request)?)
        };
        let saved = workflow::named::<Desk>(file, true, |_| Ok(false))?
            .remove(&name)
            .context("No saved profile or restore point. Reload your list.")?;
        saved.validate()?;
        let fallback = if request["fallback"].is_null() {
            None
        } else {
            let index: usize = serde_json::from_value(request["fallback"].clone())?;
            Some(
                now.displays
                    .get(index)
                    .context("Refresh displays.")?
                    .id
                    .as_str(),
            )
        };
        self.review = desk::differences(&saved, now, fallback, undo);
        self.ticket += 1;
        let rows=self.review.iter().map(|row|json!({"label":row.label,"detail":row.detail,"enabled":row.action.is_some(),"selected":row.selected})).collect::<Vec<_>>();
        Ok(
            json!({"rows":rows,"ticket":self.ticket,"presence":saved.presence(now),"saved":summarize(&saved)}),
        )
    }

    fn apply(&mut self, request: &Value) -> Result<Value> {
        confirmed(request)?;
        ensure!(
            request["ticket"] == self.ticket,
            "Review the current differences first."
        );
        let now = self.live.as_ref().context("Inspect the desktop again.")?;
        let indices: BTreeSet<usize> = serde_json::from_value(request["selected"].clone())?;
        ensure!(!indices.is_empty(), "Choose a change first.");
        let changes = indices
            .iter()
            .map(|&i| {
                self.review
                    .get(i)
                    .and_then(|row| row.action.clone())
                    .context("Only listed changes can be applied.")
            })
            .collect::<Result<Vec<_>>>()?;
        self.review.clear();
        self.ticket += 1;
        let report = restore::execute(&dock::Desktop, &now.displays, &changes, |point| {
            workflow::named::<Desk>(RECOVERY, true, |items| {
                items.clear();
                items.insert("previous".into(), point.clone());
                Ok(true)
            })?;
            Ok(())
        })?;
        self.live = report.scan.map(|mut scan| {
            scan.desk.windows.retain(|w| w.pid != self.host);
            scan.desk
        });
        Ok(
            json!({"messages":report.messages,"info":self.live.as_ref().map(summarize),"ticket":self.ticket}),
        )
    }

    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op {
            "dock.scan" => self.inspect(request),
            "dock.compare" => self.compare(request),
            "dock.apply" => self.apply(request),
            "dock.clear" => {
                self.live = None;
                self.review.clear();
                self.ticket += 1;
                Ok(json!(true))
            }
            "dock.list" | "dock.save" | "dock.remove" => {
                requested(request)?;
                let list = workflow::named::<Desk>(DESKS, true, |items| match op {
                    "dock.save" => {
                        confirmed(request)?;
                        ensure!(
                            request["ticket"] == self.ticket,
                            "Inspect this desktop again before saving."
                        );
                        let desk = self
                            .live
                            .as_ref()
                            .context("Inspect the current desktop first.")?
                            .clone();
                        workflow::add_unique(items, checked_name(request)?, desk)
                    }
                    "dock.remove" => workflow::remove(items, request),
                    _ => Ok(false),
                })?;
                Ok(json!(list.keys().collect::<Vec<_>>()))
            }
            _ => bail!("Unknown desk action."),
        }
    }
}

fn clock(value: &str) -> Result<u16> {
    let (h, m) = value.split_once(':').context("Use a local HH:MM time.")?;
    ensure!(
        h.len() <= 2 && m.len() == 2 && h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()),
        "Use a local HH:MM time."
    );
    let h: u16 = h.parse()?;
    let m: u16 = m.parse()?;
    ensure!(h < 24 && m < 60, "Use a local time from 00:00 to 23:59.");
    Ok(h * 60 + m)
}

fn local_picture(path: &Path) -> Result<()> {
    ensure!(
        files::check(path, false)?.metadata()?.len() <= images::FILE_LIMIT as u64,
        "Each wallpaper must be available locally and at most 64 MiB."
    );
    Ok(())
}

fn check_desktop(desktop: &scene::Desktop) -> Result<()> {
    desktop.validate()?;
    for screen in &desktop.screens {
        local_picture(&screen.wallpaper)?;
    }
    Ok(())
}

fn load_scene(request: &Value) -> Result<(Scene, Value)> {
    let path = files::paths(request, 1, false)?.remove(0);
    local_picture(&path)?;
    let image = pictures::preview(path)?;
    let style = serde_json::from_value(request["style"].clone())?;
    let color = serde_json::from_value(request["color"].clone())?;
    let rule = scene::Rule {
        enabled: request["enabled"] == true,
        days: serde_json::from_value(request["days"].clone())?,
        start: clock(field(request, "start")?)?,
        end: clock(field(request, "end")?)?,
        power: serde_json::from_value(request["power"].clone())?,
        setup: serde_json::from_value(request["setup"].clone())?,
    };
    let scene = Scene {
        name: checked_name(request)?,
        base: Some(image.photo),
        style,
        color,
        rule,
        ..Default::default()
    };
    scene.validate()?;
    let png = images::thumbnail(&image.bitmap)?;
    Ok((scene, json!({"png":png,"size":image.size})))
}

fn describe(desktop: &scene::Desktop) -> String {
    let mut lines = vec![format!(
        "{:?} · #{:02X}{:02X}{:02X}",
        desktop.style, desktop.color[0], desktop.color[1], desktop.color[2]
    )];
    lines.extend(
        desktop
            .screens
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{} — {}", s.label(i), s.wallpaper.display())),
    );
    lines.join("\r\n")
}

fn library() -> Result<BTreeMap<String, Scene>> {
    workflow::named(SCENES, true, |_| Ok(false))
}

fn verify(scene: &Scene, current: &scene::Desktop) -> Result<()> {
    scene.validate()?;
    for image in scene.base.iter().chain(scene.overrides.values()) {
        local_picture(&image.path)?;
    }
    pictures::verify(scene, current)
}

enum Plan {
    Manual(Scene),
    Restore(pictures::Recovery),
    Schedule(Vec<Scene>),
}

struct Schedule {
    session: scene::Session,
    profiles: Vec<Scene>,
}

#[derive(Default)]
pub struct Appearance {
    draft: Option<Scene>,
    revision: u64,
    inspected: Option<scene::Desktop>,
    pending: Option<(scene::Desktop, Plan)>,
    running: Option<Schedule>,
    ticket: u64,
}

fn read_status() -> Result<Status> {
    wallpaper::with_shell(|api| api.read())
}

impl Appearance {
    fn status(&mut self, request: &Value) -> Result<Value> {
        requested(request)?;
        let status = read_status()?;
        let screens = status
            .desktop
            .screens
            .iter()
            .enumerate()
            .map(|(i, s)| s.label(i))
            .collect::<Vec<_>>();
        let detail = describe(&status.desktop);
        let blocked = status.desktop.blocked.clone();
        self.inspected = Some(status.desktop);
        Ok(json!({"screens":screens,"detail":detail,"blocked":blocked}))
    }

    fn prepare(&mut self, request: &Value) -> Result<Value> {
        requested(request)?;
        ensure!(self.running.is_none(), "Stop your schedule first.");
        self.pending = None;
        let status = read_status()?;
        check_desktop(&status.desktop)?;
        let mut detail = String::new();
        let (plan, target) = match field(request, "mode")? {
            "Manual" => {
                let scene = library()?
                    .remove(&checked_name(request)?)
                    .context("Choose a saved scene.")?;
                verify(&scene, &status.desktop)?;
                let target = scene.plan(&status.desktop)?;
                (Plan::Manual(scene), Some(target))
            }
            "Restore" => {
                let dir = crate::data_dir()?;
                let point = pictures::Recovery::load(&dir)?.context("No local recovery point.")?;
                let target = point.plan(&dir, &status.desktop, true)?;
                check_desktop(&target)?;
                (Plan::Restore(point), Some(target))
            }
            "Schedule" => {
                let list = library()?
                    .into_values()
                    .filter(|s| s.rule.enabled)
                    .collect::<Vec<_>>();
                ensure!(!list.is_empty(), "Save a scene with a schedule rule first.");
                for scene in &list {
                    verify(scene, &status.desktop)?;
                    detail.push_str(&format!(
                        "{} · {}\r\n{}\r\n",
                        scene.name,
                        scene.rule.label(Some(&status.desktop)),
                        describe(&scene.plan(&status.desktop)?)
                    ));
                }
                detail.push_str("\r\nUpcoming transitions\r\n");
                for (at, index) in scene::upcoming(&list, &status).into_iter().take(12) {
                    let name = index.map_or("Keep current wallpaper", |i| list[i].name.as_str());
                    detail.push_str(&format!("{} · {name}\r\n", at.label()));
                }
                (Plan::Schedule(list), None)
            }
            _ => bail!("Choose a wallpaper action."),
        };
        if let Some(goal) = target {
            detail = describe(&goal);
        }
        self.ticket += 1;
        let current = describe(&status.desktop);
        self.pending = Some((status.desktop, plan));
        Ok(json!({"ticket":self.ticket,"current":current,"detail":detail}))
    }

    fn tick(&mut self) -> Result<Value> {
        let mut schedule = self
            .running
            .take()
            .context("No active wallpaper schedule.")?;
        let status = read_status()?;
        let mut message = None;
        if let Some(index) = schedule.session.transition(&schedule.profiles, &status)? {
            check_desktop(&status.desktop)?;
            let selected = &schedule.profiles[index];
            verify(selected, &status.desktop)?;
            let action = apply::Action::Scheduled {
                profiles: schedule.profiles.clone(),
                index,
                first: !schedule.session.has_point,
            };
            let result = wallpaper::with_shell(|api| {
                apply::run(api, &crate::data_dir()?, &status.desktop, action)
            })?;
            schedule.session.has_point = true;
            schedule.session.expected = result.desktop;
            message = Some(format!("Applied {}.", selected.name));
        }
        self.running = Some(schedule);
        Ok(json!({"running":true,"message":message}))
    }

    fn commit(&mut self, request: &Value) -> Result<Value> {
        confirmed(request)?;
        ensure!(
            self.running.is_none() && request["ticket"] == self.ticket,
            "Review the latest wallpaper plan."
        );
        let (expected, plan) = self.pending.take().context("Review the change first.")?;
        check_desktop(&expected)?;
        let action = match plan {
            Plan::Manual(scene) => {
                verify(&scene, &expected)?;
                apply::Action::Manual(scene)
            }
            Plan::Restore(point) => apply::Action::Restore(point),
            Plan::Schedule(profiles) => {
                self.running = Some(Schedule {
                    session: scene::Session::new(expected),
                    profiles,
                });
                return self.tick();
            }
        };
        let dir = crate::data_dir()?;
        let result = wallpaper::with_shell(|api| apply::run(api, &dir, &expected, action))?;
        Ok(json!({"running":false,"message":describe(&result.desktop)}))
    }

    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op {
            "scene.status" => self.status(request),
            "scene.preview" => {
                requested(request)?;
                let (scene, mut reply) = load_scene(request)?;
                self.revision += 1;
                reply["revision"] = json!(self.revision);
                self.draft = Some(scene);
                Ok(reply)
            }
            "scene.override" => {
                requested(request)?;
                ensure!(
                    request["revision"] == self.revision,
                    "Review the draft again."
                );
                let current = self.inspected.as_ref().context("Inspect displays first.")?;
                let index: usize = serde_json::from_value(request["index"].clone())?;
                let screen = current.screens.get(index).context("Choose a display.")?;
                let mut draft = self.draft.clone().context("Preview a scene first.")?;
                let path: PathBuf = files::paths(request, 1, false)?.remove(0);
                local_picture(&path)?;
                let image = pictures::preview(path)?;
                draft.overrides.insert(screen.id.clone(), image.photo);
                let detail = describe(&draft.plan(current)?);
                self.draft = Some(draft);
                self.revision += 1;
                Ok(json!({"detail":detail,"revision":self.revision}))
            }
            "scene.prepare" => self.prepare(request),
            "scene.apply" => self.commit(request),
            "scene.cancel" => {
                self.pending = None;
                Ok(json!(true))
            }
            "scene.tick" => self.tick(),
            "scene.stop" => {
                self.running = None;
                Ok(json!(true))
            }
            "scene.clear" => {
                self.pending = None;
                self.draft = None;
                self.inspected = None;
                Ok(json!(true))
            }
            "scene.list" | "scene.save" | "scene.remove" => {
                requested(request)?;
                ensure!(
                    op == "scene.list" || self.running.is_none(),
                    "Stop the schedule before changing saved scenes."
                );
                let list = workflow::named::<Scene>(SCENES, true, |items| match op {
                    "scene.save" => {
                        confirmed(request)?;
                        ensure!(
                            request["revision"] == self.revision,
                            "Preview the current draft before saving."
                        );
                        let scene = self.draft.as_ref().context("Preview your scene first.")?;
                        workflow::add_unique(items, scene.name.clone(), scene.clone())
                    }
                    "scene.remove" => workflow::remove(items, request),
                    _ => Ok(false),
                })?;
                if op == "scene.save" {
                    self.draft = None;
                }
                Ok(json!(list.values().map(|s|json!({"name":s.name,"rule":if s.rule.enabled{s.rule.label(None)}else{"Manual".into()}})).collect::<Vec<_>>()))
            }
            _ => bail!("Unknown appearance command."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_unreviewed_desktop_or_wallpaper_operations() {
        let mut scenes = Appearance::default();
        let mut desks = Desks::default();
        for op in [
            "scene.status",
            "scene.prepare",
            "scene.apply",
            "scene.tick",
            "scene.preview",
        ] {
            assert!(scenes.handle(op, &json!({})).is_err());
        }
        for op in ["dock.scan", "dock.apply", "dock.compare", "dock.save"] {
            assert!(desks.handle(op, &json!({})).is_err());
        }
        assert!(clock("23:60").is_err());
        assert_eq!(clock("07:31").unwrap(), 451);
    }
}
