use super::{checked_name, confirmed, desktop_coordinates, field, requested, workflow};
use anyhow::{Context, Result, bail, ensure};
use rusty_powertoys_engine::{
    local,
    orbit::{
        Window,
        favorites::{self, Favorite, Library, Review},
        project::{self, Desktop},
        restore,
    },
    win,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::File,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[path = "orbit_projects.rs"]
mod projects;

fn name(request: &Value) -> Result<String> {
    let name = checked_name(request)?;
    ensure!(
        !name.contains(project::hidden),
        "Use a visible name without hidden characters."
    );
    Ok(name)
}

fn host(request: &Value) -> Result<u32> {
    let pid: u32 = serde_json::from_value(request["host"].clone())?;
    ensure!(pid != 0, "Missing toolbox window.");
    Ok(pid)
}

fn pick(request: &Value, expected: Option<&str>) -> Result<Option<Favorite>> {
    let owner: isize = serde_json::from_value(request["owner"].clone())?;
    ensure!(owner != 0, "Use the toolbox's application picker.");
    if let Some(path) = expected {
        ensure!(
            project::launchable(path),
            "Choose a trusted local desktop .exe, not a command host, link or script."
        );
    }
    let picked = Favorite::pick(owner).map_err(anyhow::Error::msg)?;
    if let (Some(app), Some(path)) = (&picked, expected) {
        ensure!(
            app.path().to_string_lossy().to_lowercase() == path.to_lowercase(),
            "Choose the exact reviewed application."
        );
    }
    Ok(picked)
}

pub fn check_input(request: &Value) -> Result<()> {
    let paths: Vec<String> = serde_json::from_value(request["paths"].clone())?;
    let [text] = paths.as_slice() else {
        bail!("Choose one trusted desktop application for Quick launch.");
    };
    ensure!(project::launchable(text), "Choose a local desktop .exe.");
    let path = Path::new(text);
    win::check_path(path)?;
    let _parents = local::parents(path)?;
    let _file = local::open(path, false, false)?;
    favorites::check_input(path).map_err(anyhow::Error::msg)
}

fn prepare(app: Favorite) -> Result<Review> {
    let _parents = local::parents(app.path())?;
    let _file = local::open(app.path(), false, false)?;
    Review::prepare(app).map_err(anyhow::Error::msg)
}

fn start(review: &Review) -> Result<()> {
    let path = review.app().path();
    let _parents = local::parents(path)?;
    let _file = local::open(path, false, false)?;
    let _guard = review.locked_file().map_err(anyhow::Error::msg)?;
    // A launched app must never inherit the engine's private protocol pipes.
    Command::new(path)
        .current_dir(path.parent().context("Missing application folder.")?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Windows could not start the approved application.")?;
    Ok(())
}

// Old toolbox bookmarks only recorded file metadata. They can be displayed
// and removed, never turned into a Review or a saved project approval.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Legacy {
    path: PathBuf,
    stamp: win::Stamp,
}

fn legacy(request: &Value, remove: bool) -> Result<Value> {
    let old = workflow::named::<Legacy>("quick-apps.json", true, |items| {
        if !remove {
            return Ok(false);
        }
        let app = items
            .get(&checked_name(request)?)
            .context("Reload older bookmarks.")?;
        ensure!(
            request["path"] == json!(app.path) && request["stamp"] == json!(app.stamp),
            "The older bookmark changed. Reload before removing."
        );
        workflow::remove(items, request)
    })?;
    Ok(json!(
        old.into_iter()
            .map(|(name, app)| { json!({"name":name,"path":app.path,"stamp":app.stamp}) })
            .collect::<Vec<_>>()
    ))
}

#[derive(Default)]
struct Bookmarks {
    library: Option<Library>,
    picked: Option<Favorite>,
    launch: Option<Review>,
}

impl Bookmarks {
    fn saved(&self) -> Result<&Library> {
        self.library.as_ref().context("Load bookmarks first.")
    }

    fn list(&self) -> Result<Value> {
        Ok(json!(
            self.saved()?
                .entries()
                .iter()
                .map(|app| { json!({"name":app.label,"path":app.path()}) })
                .collect::<Vec<_>>()
        ))
    }

    fn cancel(&mut self) {
        self.picked = None;
        self.launch = None;
    }

    fn find(&self, path: &str) -> Result<(usize, Favorite)> {
        self.saved()?
            .entries()
            .iter()
            .enumerate()
            .find(|(_, app)| app.path().to_str() == Some(path))
            .map(|(index, app)| (index, app.clone()))
            .context("Reload and choose a verified bookmark.")
    }

    fn change(&mut self, request: &Value, remove: bool) -> Result<Value> {
        let old = request["original"]
            .as_str()
            .map(|path| self.find(path))
            .transpose()?;
        let original = old.as_ref().map(|(id, _)| *id);
        let replacement = if remove {
            ensure!(old.is_some(), "Select a bookmark.");
            None
        } else {
            let mut app = match old {
                Some((_, app)) if request["replace"] == false => app,
                _ => self.picked.clone().context("Choose the .exe again.")?,
            };
            ensure!(
                app.path().to_str() == Some(field(request, "path")?),
                "Review the selected application again."
            );
            app.label = name(request)?;
            let count = self.saved()?.entries().len() + usize::from(original.is_none());
            let position: usize = serde_json::from_value(request["position"].clone())?;
            ensure!(
                (1..=count).contains(&position) && count <= favorites::MAX_FAVORITES,
                "Choose a valid position. Save up to 64 bookmarks."
            );
            Some((position - 1, app))
        };
        let dir = crate::data_dir()?;
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("orbit-favorites.lock"))?;
        lock.try_lock()
            .context("Another toolbox is saving bookmarks.")?;
        self.library
            .as_mut()
            .context("Load bookmarks first.")?
            .save(&dir, original, replacement)
            .map_err(anyhow::Error::msg)?;
        self.cancel();
        self.list()
    }

    fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op {
            "orbit.apps" => {
                self.cancel();
                self.library = None;
                self.library =
                    Some(Library::load(&crate::data_dir()?).map_err(anyhow::Error::msg)?);
                self.list()
            }
            "orbit.older" | "orbit.removeOlder" => legacy(request, op == "orbit.removeOlder"),
            "orbit.pick" => {
                self.saved()?;
                self.launch = None;
                let Some(app) = pick(request, request["expected"].as_str())? else {
                    return Ok(Value::Null);
                };
                let result = json!({"name":app.label,"path":app.path()});
                self.picked = Some(app);
                Ok(result)
            }
            "orbit.saveApp" | "orbit.removeApp" => self.change(request, op == "orbit.removeApp"),
            "orbit.reviewLaunch" => {
                self.cancel();
                let (_, app) = self.find(field(request, "path")?)?;
                self.saved()?
                    .unchanged(&crate::data_dir()?)
                    .map_err(anyhow::Error::msg)?;
                self.launch = Some(prepare(app)?);
                Ok(Value::Null)
            }
            "orbit.launch" => {
                let review = self
                    .launch
                    .take()
                    .context("Review this verified bookmark first.")?;
                ensure!(
                    review.app().path().to_str() == Some(field(request, "path")?),
                    "The reviewed application changed."
                );
                self.saved()?
                    .unchanged(&crate::data_dir()?)
                    .map_err(anyhow::Error::msg)?;
                start(&review)?;
                Ok(Value::Null)
            }
            "orbit.cancelApp" => {
                self.cancel();
                Ok(Value::Null)
            }
            _ => bail!("Unknown bookmark action."),
        }
    }
}

struct Session<'a> {
    native: &'a restore::Windows,
    host: u32,
    approvals: Option<&'a BTreeMap<String, Review>>,
}

impl Desktop for Session<'_> {
    fn windows(&self) -> Result<Vec<Window>, String> {
        let mut windows = self.native.windows()?;
        windows.retain(|w| w.pid != self.host);
        Ok(windows)
    }
    fn displays(&self) -> Result<Vec<project::Display>, String> {
        self.native.displays()
    }
    fn running(&self, image: &str) -> Result<bool, String> {
        self.native.running(image)
    }
    fn place(&self, window: &Window, placement: &project::Placement) -> Result<(), String> {
        if !self
            .displays()?
            .iter()
            .any(|d| projects::same_display(d, &placement.display))
        {
            return Err("Display changed. Review this workspace again.".into());
        }
        self.native.place(window, placement)
    }
    fn start(&self, approval: &project::Approval) -> Result<(), String> {
        let image = approval.path().to_string_lossy().to_lowercase();
        let review = self
            .approvals
            .and_then(|map| map.get(&image))
            .filter(|review| review.app().path() == approval.path())
            .ok_or("Choose this exact application again.")?;
        start(review).map_err(|e| format!("{e:#}"))
    }
}

fn desktop<T>(
    host: u32,
    approvals: Option<&BTreeMap<String, Review>>,
    work: impl FnOnce(&Session<'_>) -> Result<T, String>,
) -> Result<T> {
    desktop_coordinates();
    restore::on_desktop(|native| {
        work(&Session {
            native,
            host,
            approvals,
        })
    })
    .map_err(anyhow::Error::msg)
}

#[derive(Default)]
pub struct QuickLaunch {
    apps: Bookmarks,
    projects: projects::Projects,
    windows: Vec<Window>,
    generation: u64,
    host: u32,
}

impl QuickLaunch {
    fn windows(&mut self, request: &Value) -> Result<Value> {
        let host = host(request)?;
        let windows = desktop(host, None, |d| d.windows())?;
        self.windows = windows;
        self.host = host;
        self.generation += 1;
        let rows = self
            .windows
            .iter()
            .enumerate()
            .map(|(id, w)| {
                json!({"id":id,"title":w.title,"app":w.app,"key":w.key,"desktop":w.desktop,
                "pid":w.pid,"screen":w.screen,"here":w.here,"minimized":w.minimized})
            })
            .collect::<Vec<_>>();
        Ok(json!({"generation":self.generation,"windows":rows}))
    }

    fn switch(&self, request: &Value) -> Result<Value> {
        ensure!(
            request["generation"] == self.generation,
            "Refresh the window list."
        );
        let id: usize = serde_json::from_value(request["id"].clone())?;
        let window = self.windows.get(id).context("List open windows first.")?;
        let current = desktop(self.host, None, |d| d.windows())?;
        let target = current
            .iter()
            .find(|w| {
                w.handle == window.handle
                    && w.pid == window.pid
                    && w.key == window.key
                    && w.title == window.title
                    && w.class == window.class
                    && w.valid()
            })
            .context("Window closed or changed. Refresh the list.")?;
        Ok(json!({"hwnd":target.handle,"pid":target.pid,"minimized":target.minimized}))
    }

    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        requested(request)?;
        if !matches!(
            op,
            "orbit.apps"
                | "orbit.older"
                | "orbit.projects"
                | "orbit.clear"
                | "orbit.cancelApp"
                | "orbit.cancelProject"
        ) {
            confirmed(request)?;
        }
        match op {
            "orbit.windows" => self.windows(request),
            "orbit.switch" => self.switch(request),
            "orbit.clear" => {
                self.apps = Bookmarks::default();
                self.projects.clear();
                self.windows.clear();
                self.generation += 1;
                Ok(Value::Null)
            }
            "orbit.group" => self.projects.group(request, &self.windows),
            "orbit.projects"
            | "orbit.capture"
            | "orbit.saveProject"
            | "orbit.removeProject"
            | "orbit.review"
            | "orbit.cancelProject"
            | "orbit.approve"
            | "orbit.revoke"
            | "orbit.restore" => self.projects.handle(op, request),
            _ => self.apps.handle(op, request),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_implicit_discovery_launch_or_desktop_change() {
        let mut quick = QuickLaunch::default();
        for op in [
            "orbit.windows",
            "orbit.switch",
            "orbit.pick",
            "orbit.saveApp",
            "orbit.reviewLaunch",
            "orbit.launch",
            "orbit.removeApp",
            "orbit.removeOlder",
            "orbit.group",
            "orbit.review",
            "orbit.capture",
            "orbit.saveProject",
            "orbit.removeProject",
            "orbit.approve",
            "orbit.restore",
        ] {
            assert!(quick.handle(op, &json!({"requested":true})).is_err());
            assert!(quick.handle(op, &json!({"confirmed":true})).is_err());
        }
        for op in ["orbit.apps", "orbit.projects", "orbit.older"] {
            assert!(quick.handle(op, &json!({})).is_err());
        }
    }

    #[test]
    fn metadata_or_a_supplied_path_cannot_become_a_bookmark_or_approval() {
        let path = r"C:\Demo\Editor.exe";
        let mut engine = crate::app::Engine::default();
        for op in [
            "desk.register",
            "desk.launch",
            "orbit.saveApp",
            "orbit.reviewLaunch",
            "orbit.launch",
            "orbit.approve",
        ] {
            assert!(
                engine
                    .handle(&json!({
                        "op":op, "path":path, "paths":[path], "name":"Editor", "position":1,
                        "stamp":{"volume":1,"id":2,"size":3,"modified":4,"created":5},
                        "requested":true, "confirmed":true, "approved":true, "revision":0
                    }))
                    .is_err()
            );
        }
        for paths in [
            json!([]),
            json!([path, path]),
            json!(["relative.exe"]),
            json!([r"C:\Tools\cmd.exe"]),
            json!([r"\\server\share\editor.exe"]),
            json!([r"C:\Tools\alias.lnk"]),
            json!([r"C:\App.exe:other.exe"]),
        ] {
            assert!(
                engine
                    .handle(&json!({"op":"file.tray","tool":"orbit","paths":paths}))
                    .is_err()
            );
        }
    }
}
