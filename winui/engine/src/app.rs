use anyhow::{Context, Result, bail, ensure};
use rusty_powertoys_engine::{
    bench::Recipe,
    desktop::{self, Bounds, Desktop, Display, Session, TILES, Window},
    mixer,
    native::{self, Windows},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{ErrorKind, Read},
};
use windows_sys::Win32::{
    System::SystemInformation::GetTickCount64,
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        WindowsAndMessaging::{GetForegroundWindow, IsIconic, IsWindowVisible},
    },
};

#[path = "clips.rs"]
mod clips;
#[path = "desktop_tools.rs"]
mod desktop_tools;
#[path = "developer.rs"]
mod developer;
#[path = "documents.rs"]
mod documents;
#[path = "files.rs"]
mod files;
#[path = "images.rs"]
mod images;
#[path = "launcher.rs"]
mod launcher;
#[path = "pointer.rs"]
mod pointer;
#[path = "profiles.rs"]
mod profiles;
#[path = "quick_launch.rs"]
mod quick_launch;
#[path = "quick_preview.rs"]
mod quick_preview;
#[path = "workflow.rs"]
mod workflow;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Tool {
    Board,
    Mixer,
    Bench,
    Ruler,
    Accents,
    Guide,
    Templates,
    Registry,
    Hosts,
    Path,
    Profiles,
    Integrity,
    Peek,
    Locks,
    Batch,
    Images,
    Finder,
    Devtools,
    Lens,
    Canvas,
    Spec,
    Recall,
    Zones,
    Displays,
    Jump,
    Focus,
    Awake,
    Sets,
    Orbit,
    Dock,
    Scenes,
    Gesture,
    Pointer,
    Mosaic,
}

fn field<'a>(request: &'a Value, key: &str) -> Result<&'a str> {
    request[key]
        .as_str()
        .with_context(|| format!("Choose a value for {key}."))
}

fn checked_name(request: &Value) -> Result<String> {
    let name = field(request, "name")?.trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 48 && !name.chars().any(char::is_control),
        "Use a name of 1–48 characters without line breaks."
    );
    Ok(name.to_owned())
}

fn confirmed(request: &Value) -> Result<()> {
    ensure!(
        request["confirmed"] == true,
        "Review this action and confirm it first."
    );
    Ok(())
}

fn requested(request: &Value) -> Result<()> {
    ensure!(
        request["requested"] == true,
        "Choose this action explicitly."
    );
    Ok(())
}

fn favorites(change: Option<(Tool, bool)>) -> Result<Value> {
    let dir = crate::data_dir()?;
    let path = dir.join("favorites.json");
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("favorites.lock"))?;
    lock.try_lock()
        .context("Another window is saving favorites. Try again.")?;
    let mut list: BTreeSet<Tool> = match File::open(&path) {
        Ok(file) => {
            let mut data = vec![];
            file.take(4097).read_to_end(&mut data)?;
            ensure!(data.len() <= 4096, "Favorites file is too large.");
            serde_json::from_slice(&data)
                .context("Cannot read favorites. The file was left alone.")?
        }
        Err(e) if e.kind() == ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => return Err(e.into()),
    };
    if let Some((tool, pinned)) = change {
        if pinned {
            list.insert(tool);
        } else {
            list.remove(&tool);
        }
        crate::store::save(&path, serde_json::to_vec(&list)?)?;
    }
    Ok(json!(list))
}

fn coordinates(bounds: Bounds) -> [i32; 4] {
    [bounds.x, bounds.y, bounds.w, bounds.h]
}

#[derive(Default)]
struct Snapshot {
    generation: u64,
    windows: Vec<Window>,
    displays: Vec<Display>,
}

impl Snapshot {
    fn clear(&mut self) {
        self.generation += 1;
        self.windows.clear();
        self.displays.clear();
    }

    fn ensure_current(&self, request: &Value) -> Result<()> {
        ensure!(
            request["generation"] == self.generation,
            "Refresh and review the current desktop."
        );
        Ok(())
    }

    fn window(&self, request: &Value) -> Result<&Window> {
        self.ensure_current(request)?;
        let index: usize = serde_json::from_value(request["window"].clone())?;
        self.windows.get(index).context("Choose a listed window.")
    }

    fn layout(&self, request: &Value) -> Result<(Display, usize, i32, Bounds)> {
        self.ensure_current(request)?;
        let index: usize = serde_json::from_value(request["display"].clone())?;
        let display = *self.displays.get(index).context("Choose a display.")?;
        let tile: usize = serde_json::from_value(request["tile"].clone())?;
        let inset: i32 = serde_json::from_value(request["inset"].clone())?;
        ensure!(
            tile < TILES.len() && (0..=32).contains(&inset),
            "Choose a layout and an inset of 0–32 px."
        );
        Ok((
            display,
            tile,
            inset,
            desktop::tile(display.work, tile, inset),
        ))
    }
}

pub struct Engine {
    session: Session<Windows>,
    snapshot: Snapshot,
    files: files::Files,
    developer: developer::Bench,
    documents: documents::Documents,
    images: images::Images,
    workflow: workflow::Workflow,
    desk: desktop_tools::DesktopTools,
    quick: quick_launch::QuickLaunch,
    desks: profiles::Desks,
    scenes: profiles::Appearance,
    gesture: pointer::Gestures,
    pointer: pointer::Pointer,
    clips: clips::Clips,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            session: Session::new(Windows),
            snapshot: Snapshot::default(),
            files: files::Files::default(),
            developer: developer::Bench::default(),
            documents: documents::Documents::default(),
            images: images::Images::default(),
            workflow: workflow::Workflow::default(),
            desk: desktop_tools::DesktopTools::default(),
            quick: quick_launch::QuickLaunch::default(),
            desks: profiles::Desks::default(),
            scenes: profiles::Appearance::default(),
            gesture: pointer::Gestures::default(),
            pointer: pointer::Pointer::default(),
            clips: clips::Clips::default(),
        }
    }
}

fn desktop_coordinates() {
    // The engine is a separate process from the DPI-aware XAML window.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn capture(request: &Value) -> Result<Value> {
    ensure!(
        request["requested"] == true,
        "Choose a point or pixel explicitly."
    );
    let owner = request["owner"].as_i64().context("Window required.")? as isize;
    let at = request["at"].as_u64().context("Missing capture time.")?;
    let visible = unsafe {
        owner != 0
            && GetForegroundWindow() as isize == owner
            && IsWindowVisible(owner as _) != 0
            && IsIconic(owner as _) == 0
    };
    ensure!(
        visible && unsafe { GetTickCount64() }.abs_diff(at) < 1000,
        "Pick canceled. Keep the toolbox in front and try again."
    );
    desktop_coordinates();
    match request["kind"].as_str() {
        Some("pixel") => Ok(json!(mixer::hex(
            native::pixel().map_err(anyhow::Error::msg)?
        ))),
        Some("point") => Ok(json!(native::cursor().map_err(anyhow::Error::msg)?)),
        _ => bail!("Choose a point or pixel."),
    }
}

fn measure(a: [i32; 2], b: [i32; 2]) -> Value {
    let dx = f64::from(b[0]) - f64::from(a[0]);
    let dy = f64::from(b[1]) - f64::from(a[1]);
    let angle = if dx == 0. && dy == 0. {
        "Same position".to_owned()
    } else {
        format!("{:.1}°", dy.atan2(dx).to_degrees().rem_euclid(360.))
    };
    json!({"distance": format!("{:.2} px", dx.hypot(dy)), "angle": angle,
        "offset": format!("Δx {dx:+}    Δy {dy:+}")})
}

impl Engine {
    fn state(&self) -> Value {
        let pins: Vec<_> = self
            .snapshot
            .windows
            .iter()
            .enumerate()
            .filter(|(_, w)| self.session.pins.contains(&w.id))
            .map(|(i, _)| i)
            .collect();
        json!({"pins": pins, "count": self.session.pins.len(),
            "undo": self.session.previous.as_ref().map(|window| &window.title)})
    }

    fn refresh(&mut self, request: &Value) -> Result<Value> {
        ensure!(request["requested"] == true, "Use Refresh to list windows.");
        let host: u32 = serde_json::from_value(request["host"].clone())?;
        ensure!(host != 0, "Missing preview process.");
        self.snapshot.clear();
        desktop_coordinates();
        let displays = Windows.displays().map_err(anyhow::Error::msg)?;
        let mut windows = native::windows().map_err(anyhow::Error::msg)?;
        windows.retain(|w| w.id.process != host);
        self.snapshot.windows = windows;
        self.snapshot.displays = displays;
        let windows: Vec<_> = self
            .snapshot
            .windows
            .iter()
            .enumerate()
            .map(|(index, w)| {
                json!({"index": index, "title": w.title, "state": format!("{:?}", w.state),
                "size": w.bounds.size(), "external": w.top && !self.session.pins.contains(&w.id)})
            })
            .collect();
        let displays: Vec<_> = self.snapshot.displays.iter().enumerate().map(|(i, d)| {
            let primary = if d.primary { " (primary)" } else { "" };
            json!({"name": format!("Display {}{}  ·  {} px", i + 1, primary, d.work.size()), "work": coordinates(d.work)})
        }).collect();
        Ok(
            json!({"windows": windows, "displays": displays, "generation": self.snapshot.generation,
            "tiles": TILES.iter().map(|t| t.0).collect::<Vec<_>>(), "status": self.state()}),
        )
    }

    fn change(&mut self, op: &str, request: &Value) -> Result<Value> {
        ensure!(
            request["confirmed"] == true,
            "Review the window action first."
        );
        match op {
            "foreground_pin" => {
                requested(request)?;
                let hwnd: isize = serde_json::from_value(request["hwnd"].clone())?;
                let host: u32 = serde_json::from_value(request["host"].clone())?;
                let at = request["at"].as_u64().context("Missing shortcut time.")?;
                ensure!(
                    hwnd != 0
                        && host != 0
                        && unsafe {
                            GetForegroundWindow() as isize == hwnd
                                && GetTickCount64().abs_diff(at) < 1000
                        },
                    "The foreground app changed. Try the shortcut again."
                );
                let id = Windows
                    .identity(hwnd)
                    .filter(|id| id.process != host)
                    .context("Select a different desktop window first.")?;
                if self.session.pins.contains(&id) {
                    self.session.release(id).map_err(anyhow::Error::msg)?;
                } else {
                    self.session.pin(id).map_err(anyhow::Error::msg)?;
                }
            }
            "release_all" => self.session.release_all().map_err(anyhow::Error::msg)?,
            "undo" => {
                let previous = self.session.previous.as_ref().context("No move to undo.")?;
                ensure!(
                    request["title"] == previous.title,
                    "The previous move changed."
                );
                self.session.undo().map_err(anyhow::Error::msg)?;
            }
            "release" => {
                let window = self.snapshot.window(request)?;
                self.session
                    .release(window.id)
                    .map_err(anyhow::Error::msg)?;
            }
            "pin" | "place" => {
                let window = self.snapshot.window(request)?;
                ensure!(
                    Windows
                        .inspect(window.id)
                        .is_some_and(|w| w.title == window.title),
                    "This window changed. Refresh and check it again."
                );
                if op == "pin" {
                    self.session.pin(window.id).map_err(anyhow::Error::msg)?;
                } else {
                    let (display, tile, inset, bounds) = self.snapshot.layout(request)?;
                    ensure!(
                        request["target"] == json!(coordinates(bounds)),
                        "Review the updated layout."
                    );
                    self.session
                        .arrange(window.id, display, tile, inset)
                        .map_err(anyhow::Error::msg)?;
                }
            }
            _ => bail!("Unknown window action."),
        }
        Ok(self.state())
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        let text = |key: &str| request[key].as_str().context("Enter a value.");
        match text("op")? {
            "file.tray" if request["tool"] == "orbit" => {
                quick_launch::check_input(request)?;
                self.files.handle("file.tray", request)
            }
            op if op.starts_with("file.") => self.files.handle(op, request),
            op if op.starts_with("doc.") => self.documents.handle(op, request),
            op if op.starts_with("dev.") => self.developer.handle(op, request),
            op if op.starts_with("image.") => self.images.handle(op, request),
            op if op.starts_with("dock.") => self.desks.handle(op, request),
            op if op.starts_with("scene.") => self.scenes.handle(op, request),
            op if op.starts_with("gesture.") => self.gesture.handle(op, request),
            op if op.starts_with("pointer.") => self.pointer.handle(op, request),
            op if op.starts_with("clip.") => self.clips.handle(op, request),
            op if op.starts_with("launcher.") => launcher::handle(op, request),
            op if op.starts_with("orbit.") => self.quick.handle(op, request),
            op if op.starts_with("desk.") => self.desk.handle(op, request, &self.session),
            op if ["focus.", "awake.", "set.", "paste."]
                .iter()
                .any(|prefix| op.starts_with(prefix)) =>
            {
                self.workflow.handle(op, request)
            }
            "favorites" => favorites(None),
            "favorite" => favorites(Some((
                serde_json::from_value(request["tool"].clone())?,
                request["pinned"]
                    .as_bool()
                    .context("Choose pin or unpin.")?,
            ))),
            "bench" => {
                serde_json::from_value::<Recipe>(request["recipe"].clone())?.apply(text("input")?)
            }
            "compare" => mixer::compare(text("ink")?, text("paper")?),
            "capture" => capture(request),
            "measure" => Ok(measure(
                serde_json::from_value(request["a"].clone())?,
                serde_json::from_value(request["b"].clone())?,
            )),
            "refresh" => self.refresh(request),
            "clear" => {
                self.snapshot.clear();
                Ok(self.state())
            }
            "layout" => Ok(json!(coordinates(self.snapshot.layout(request)?.3))),
            op @ ("pin" | "release" | "release_all" | "place" | "undo" | "foreground_pin") => {
                self.change(op, request)
            }
            _ => bail!("Unknown toolbox command."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrequested_actions_are_rejected_without_touching_the_desktop() {
        let mut engine = Engine::default();
        for op in [
            "refresh",
            "capture",
            "place",
            "pin",
            "foreground_pin",
            "release_all",
            "undo",
        ] {
            assert!(engine.handle(&json!({"op": op})).is_err());
        }
    }

    #[test]
    fn preview_uses_snapshot_work_area_and_rejects_invalid_or_stale_layouts() {
        let mut engine = Engine::default();
        engine.snapshot.displays.push(Display {
            handle: 7,
            primary: false,
            work: Bounds {
                x: -1920,
                y: -40,
                w: 1920,
                h: 1040,
            },
        });
        let mut request = json!({"op":"layout", "generation":0, "display":0, "tile":1, "inset":8});
        assert_eq!(
            engine.handle(&request).unwrap(),
            json!([-952, -32, 944, 1024])
        );
        request["tile"] = json!(15);
        assert!(engine.handle(&request).is_err());
        request["tile"] = json!(1);
        request["inset"] = json!(-5);
        assert!(engine.handle(&request).is_err());
        request["inset"] = json!(8);
        request["generation"] = json!(1);
        assert!(engine.handle(&request).is_err());
    }

    #[test]
    fn ruler_handles_negative_origins_and_degenerate_segments() {
        let result = measure([-3, 4], [0, 0]);
        assert_eq!(result["distance"], "5.00 px");
        assert_eq!(result["angle"], "306.9°");
        assert_eq!(measure([3, 2], [3, 2])["angle"], "Same position");
    }
}
