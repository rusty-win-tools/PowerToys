use super::{
    Snapshot, checked_name, confirmed, coordinates, desktop_coordinates, field, files, requested,
    workflow,
};
use anyhow::{Context, Result, bail, ensure};
use rusty_powertoys_engine::{
    desktop::{Bounds, Desktop, Display, Session, State, Window, WindowId},
    local,
    native::{self, Windows},
    win,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use windows_sys::Win32::{
    Foundation::FILETIME,
    Graphics::Gdi::{GetMonitorInfoW, MONITORINFO},
    System::{
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    },
    UI::WindowsAndMessaging::SetCursorPos,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CropBoard {
    columns: u8,
    tiles: Vec<BoardItem>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BoardItem {
    label: String,
    place: Option<[u8; 4]>,
    content: BoardTile,
}

#[derive(Serialize, Deserialize)]
enum Tone {
    Normal,
    Accent,
    Green,
    Orange,
}

#[derive(Serialize, Deserialize)]
enum Metric {
    Both,
    Cpu,
    Memory,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
enum BoardTile {
    Crop {
        region: [u8; 4],
    },
    Clock {
        utc: bool,
        twelve: bool,
        seconds: bool,
        date: bool,
    },
    Countdown {
        seconds: u32,
    },
    Note {
        text: String,
        size: u8,
        tone: Tone,
    },
    Load {
        metric: Metric,
        capacity: bool,
    },
}

fn area([x, y, w, h]: [u8; 4]) -> bool {
    w > 0 && h > 0 && u16::from(x) + u16::from(w) <= 100 && u16::from(y) + u16::from(h) <= 100
}

impl CropBoard {
    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=4).contains(&self.columns) && (1..=12).contains(&self.tiles.len()),
            "Use 1–12 tiles and 1–4 columns."
        );
        for tile in &self.tiles {
            ensure!(
                tile.label.chars().count() <= 80 && !tile.label.chars().any(char::is_control),
                "Use a short tile label without line breaks."
            );
            ensure!(
                tile.place.is_none_or(area),
                "Position the tile inside the board."
            );
            match &tile.content {
                BoardTile::Crop { region } => {
                    ensure!(area(*region), "Choose an area inside the source window.")
                }
                BoardTile::Countdown { seconds } => ensure!(
                    (1..86400).contains(seconds),
                    "Use a countdown between 1 second and 23:59:59."
                ),
                BoardTile::Note { text, size, .. } => ensure!(
                    !text.trim().is_empty()
                        && text.encode_utf16().count() <= 2048
                        && !text.contains('\0')
                        && (12..=40).contains(size),
                    "Use a nonempty note of up to 2,048 characters and a font size from 12 to 40."
                ),
                _ => {}
            }
        }
        Ok(())
    }
}

fn boards(op: &str, request: &Value) -> Result<Value> {
    requested(request)?;
    if op != "desk.boards" {
        confirmed(request)?;
    }
    let items = workflow::named::<CropBoard>("live-layouts.json", true, |items| {
        for existing in items.values() {
            existing.validate()?;
        }
        if op == "desk.boards" {
            return Ok(false);
        }
        let name = checked_name(request)?;
        ensure!(
            request["previous"] == json!(items.get(&name)),
            "The saved board changed. Reload your layouts before replacing or removing it."
        );
        if op == "desk.removeBoard" {
            return workflow::remove(items, request);
        }
        let board: CropBoard = serde_json::from_value(request["board"].clone())?;
        board.validate()?;
        if let Some(existing) = items.get_mut(&name) {
            *existing = board;
            return Ok(true);
        }
        workflow::add_unique(items, name, board)
    })?;
    Ok(json!(items))
}

fn usage(now: [u64; 3], before: [u64; 3]) -> Option<f64> {
    let total = now[1]
        .checked_sub(before[1])?
        .checked_add(now[2].checked_sub(before[2])?)?;
    if total == 0 {
        return None;
    }
    let busy = total.checked_sub(now[0].checked_sub(before[0])?)?;
    Some(100. * busy as f64 / total as f64)
}

fn sample_load(request: &Value) -> Result<Value> {
    requested(request)?;
    confirmed(request)?;
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    ensure!(
        unsafe {
            GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0
                && GlobalMemoryStatusEx(&mut mem) != 0
        },
        "System counters unavailable."
    );
    let sample = [idle, kernel, user]
        .map(|t| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime));
    let cpu = serde_json::from_value::<Option<[u64; 3]>>(request["before"].clone())?
        .and_then(|old| usage(sample, old));
    Ok(
        json!({"sample":sample,"cpu":cpu,"memory":mem.dwMemoryLoad,"total":mem.ullTotalPhys,"free":mem.ullAvailPhys}),
    )
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Grid {
    columns: Vec<u32>,
    rows: Vec<u32>,
    inset: i32,
    #[serde(default)]
    splits: Vec<Split>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Split {
    zone: usize,
    vertical: bool,
    percent: i32,
}

fn edges(start: i32, size: i32, weights: &[u32]) -> Result<Vec<i32>> {
    ensure!(
        (1..=6).contains(&weights.len()) && weights.iter().all(|w| (1..=100).contains(w)),
        "Use 1–6 weights per axis, each from 1 to 100."
    );
    let sum = weights.iter().sum::<u32>();
    let mut used = 0;
    let mut result = vec![start];
    for weight in weights {
        used += weight;
        let edge = i64::from(start) + i64::from(used) * i64::from(size) / i64::from(sum);
        result.push(edge.try_into()?);
    }
    Ok(result)
}

impl Grid {
    fn zones(&self, work: Bounds) -> Result<Vec<Bounds>> {
        ensure!(
            self.columns.len() * self.rows.len() + self.splits.len() <= 12
                && (0..=32).contains(&self.inset),
            "Use up to 12 zones and an inset of 0–32 px."
        );
        let horizontal = edges(work.x, work.w, &self.columns)?;
        let vertical = edges(work.y, work.h, &self.rows)?;
        let mut zones = vec![];
        for y in vertical.windows(2) {
            for x in horizontal.windows(2) {
                zones.push(Bounds {
                    x: x[0],
                    y: y[0],
                    w: x[1] - x[0],
                    h: y[1] - y[0],
                });
            }
        }
        for split in &self.splits {
            ensure!((1..100).contains(&split.percent), "Use a split of 1–99%.");
            let first = zones
                .get_mut(split.zone)
                .context("Choose an existing zone.")?;
            let mut second = *first;
            if split.vertical {
                first.w = (i64::from(first.w) * i64::from(split.percent) / 100).try_into()?;
                second.x += first.w;
                second.w -= first.w;
            } else {
                first.h = (i64::from(first.h) * i64::from(split.percent) / 100).try_into()?;
                second.y += first.h;
                second.h -= first.h;
            }
            zones.push(second);
        }
        for zone in &mut zones {
            zone.x += self.inset;
            zone.y += self.inset;
            zone.w -= 2 * self.inset;
            zone.h -= 2 * self.inset;
            ensure!(
                zone.w >= 48 && zone.h >= 48,
                "A zone is too small. Reduce the inset or change weights or splits."
            );
        }
        Ok(zones)
    }
}

fn grid(request: &Value) -> Result<Grid> {
    let weights = |name| -> Result<Vec<u32>> {
        field(request, name)?
            .split(':')
            .map(|w| {
                w.trim()
                    .parse()
                    .context("Separate positive whole weights with colons.")
            })
            .collect()
    };
    let grid = Grid {
        columns: weights("columns")?,
        rows: weights("rows")?,
        inset: serde_json::from_value(request["inset"].clone())?,
        splits: request
            .get("splits")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default(),
    };
    grid.zones(Bounds {
        x: 0,
        y: 0,
        w: 16384,
        h: 16384,
    })?;
    Ok(grid)
}

fn grid_library(op: &str, request: &Value) -> Result<Value> {
    let items = workflow::named::<Grid>("zones.json", false, |items| match op {
        "desk.grids" => Ok(false),
        "desk.saveGrid" => {
            confirmed(request)?;
            workflow::add_unique(items, checked_name(request)?, grid(request)?)
        }
        "desk.removeGrid" => workflow::remove(items, request),
        _ => bail!("Unknown layout action."),
    })?;
    Ok(json!(items))
}

fn map(displays: &[Display]) -> Result<Vec<Value>> {
    displays.iter().enumerate().map(|(i,d)|{
        let mut info=MONITORINFO{cbSize:size_of::<MONITORINFO>() as u32,..Default::default()};
        ensure!(unsafe{GetMonitorInfoW(d.handle as _,&mut info)}!=0,"Monitor unavailable. Refresh the display map.");
        let r=info.rcMonitor;
        let role=if d.primary{" • primary"}else{""};
        Ok(json!({"work":coordinates(d.work),"screen":[r.left,r.top,r.right-r.left,r.bottom-r.top],
            "label":format!("Display {}{role} · {} × {}",i+1,r.right-r.left,r.bottom-r.top)}))
    }).collect()
}

fn target(display: &Display, request: &Value) -> Result<[i32; 2]> {
    let [x, y]: [i32; 2] = serde_json::from_value(request["point"].clone())?;
    let work = display.work;
    ensure!(
        (0..work.w).contains(&x) && (0..work.h).contains(&y),
        "Pick an offset inside the selected work area."
    );
    Ok([work.x + x, work.y + y])
}

fn app_file(path: &Path) -> Result<win::Stamp> {
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
        "Choose an executable (.exe) only."
    );
    let stamp = win::stamp(&files::check(path, false)?)?;
    ensure!(stamp.size > 0, "The selected application is empty.");
    Ok(stamp)
}

#[derive(Deserialize, Serialize)]
struct Bookmark {
    path: PathBuf,
    stamp: win::Stamp,
}

fn apps(op: &str, request: &Value) -> Result<Value> {
    requested(request)?;
    let items = workflow::named::<Bookmark>("quick-apps.json", true, |items| match op {
        "desk.apps" | "desk.launch" => Ok(false),
        "desk.register" => {
            confirmed(request)?;
            let path = files::paths(request, 1, false)?.remove(0);
            workflow::add_unique(
                items,
                checked_name(request)?,
                Bookmark {
                    stamp: app_file(&path)?,
                    path,
                },
            )
        }
        "desk.removeApp" => workflow::remove(items, request),
        _ => bail!("Unknown app action."),
    })?;
    if op == "desk.launch" {
        confirmed(request)?;
        let bookmark = items
            .get(&checked_name(request)?)
            .context("Refresh the saved apps list.")?;
        let path = &bookmark.path;
        ensure!(
            request["path"] == json!(path),
            "The program changed. Refresh and review again."
        );
        let _parents = local::parents(path)?;
        let file = win::open(path, false)?;
        ensure!(
            path.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
                && win::stamp(&file)? == bookmark.stamp,
            "The program changed. Review it and add it again."
        );
        Command::new(path)
            .current_dir(path.parent().context("Missing program folder.")?)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        return Ok(json!(true));
    }
    Ok(json!(
        items
            .iter()
            .map(|(name, item)| json!({"name":name,"path":item.path}))
            .collect::<Vec<_>>()
    ))
}

#[derive(Default)]
pub struct DesktopTools {
    zones: Snapshot,
    switch: Snapshot,
    crops: Snapshot,
    map: Snapshot,
    jump: Snapshot,
    previous_pointer: Option<([i32; 2], Vec<Display>)>,
    undo: Vec<Window>,
}

impl DesktopTools {
    fn snapshot(&mut self, key: &str) -> Result<&mut Snapshot> {
        match key {
            "zones" => Ok(&mut self.zones),
            "orbit" => Ok(&mut self.switch),
            "mosaic" => Ok(&mut self.crops),
            "jump" => Ok(&mut self.jump),
            "displays" => Ok(&mut self.map),
            _ => bail!("Choose a desktop tool."),
        }
    }

    fn refresh(&mut self, request: &Value) -> Result<Value> {
        requested(request)?;
        let key = field(request, "tool")?;
        let snapshot = self.snapshot(key)?;
        desktop_coordinates();
        let displays = Windows.displays().map_err(anyhow::Error::msg)?;
        let mapped = map(&displays)?;
        let mut windows = vec![];
        if matches!(key, "orbit" | "mosaic" | "zones") {
            let host: u32 = serde_json::from_value(request["host"].clone())?;
            ensure!(host != 0, "Missing host process.");
            windows = native::windows().map_err(anyhow::Error::msg)?;
            windows.retain(|w| {
                w.id.process != host
                    && match key {
                        "zones" => w.state == State::Normal,
                        "mosaic" => w.state != State::Minimized,
                        _ => true,
                    }
            });
        }
        snapshot.clear();
        snapshot.displays = displays;
        snapshot.windows = windows;
        let items = snapshot
            .windows
            .iter()
            .map(
                |w| json!({"title":w.title,"state":format!("{:?}",w.state),"size":w.bounds.size()}),
            )
            .collect::<Vec<_>>();
        Ok(json!({"generation":snapshot.generation,"windows":items,"displays":mapped}))
    }

    fn place(&mut self, op: &str, request: &Value, session: &Session<Windows>) -> Result<Value> {
        self.zones.ensure_current(request)?;
        let index: usize = serde_json::from_value(request["display"].clone())?;
        let display = *self
            .zones
            .displays
            .get(index)
            .context("Choose a display.")?;
        let zones = grid(request)?.zones(display.work)?;
        let preview = json!(zones.iter().copied().map(coordinates).collect::<Vec<_>>());
        if op == "desk.layout" {
            return Ok(preview);
        }
        confirmed(request)?;
        ensure!(
            preview == request["targets"],
            "Refresh and review the layout again."
        );
        let choices: Vec<Option<usize>> = serde_json::from_value(request["choices"].clone())?;
        ensure!(choices.len() == zones.len(), "Assign one window per zone.");
        let mut selected = HashSet::new();
        let mut assignments: Vec<(WindowId, Bounds)> = vec![];
        for (choice, bounds) in choices.into_iter().zip(zones) {
            if let Some(id) = choice {
                ensure!(
                    selected.insert(id),
                    "Each window may be assigned to only one zone."
                );
                let w = self
                    .zones
                    .windows
                    .get(id)
                    .context("Refresh the list of windows.")?;
                ensure!(
                    Windows.inspect(w.id).is_some_and(
                        |current| current.title == w.title && current.bounds == w.bounds
                    ),
                    "A window changed since review. Refresh and try again."
                );
                assignments.push((w.id, bounds));
            }
        }
        session
            .arrange_group(display, &assignments, &mut self.undo)
            .map_err(anyhow::Error::msg)?;
        Ok(json!(self.undo.len()))
    }

    pub fn handle(
        &mut self,
        op: &str,
        request: &Value,
        session: &Session<Windows>,
    ) -> Result<Value> {
        match op {
            "desk.refresh" => self.refresh(request),
            "desk.clear" => {
                self.snapshot(field(request, "tool")?)?.clear();
                Ok(json!(true))
            }
            "desk.grids" | "desk.saveGrid" | "desk.removeGrid" => grid_library(op, request),
            "desk.boards" | "desk.saveBoard" | "desk.removeBoard" => boards(op, request),
            "desk.sampleLoad" => sample_load(request),
            "desk.layout" | "desk.arrange" => self.place(op, request, session),
            "desk.undo" => {
                confirmed(request)?;
                ensure!(!self.undo.is_empty(), "There is no layout to undo.");
                session
                    .restore_group(&mut self.undo)
                    .map_err(anyhow::Error::msg)?;
                Ok(json!(true))
            }
            "desk.jump" => {
                confirmed(request)?;
                self.jump.ensure_current(request)?;
                let i: usize = serde_json::from_value(request["display"].clone())?;
                let display = self.jump.displays.get(i).context("Choose a display.")?;
                let [x, y] = target(display, request)?;
                ensure!(
                    Windows
                        .displays()
                        .map_err(anyhow::Error::msg)?
                        .contains(display),
                    "Displays changed. Refresh the map."
                );
                let (old_x, old_y) = native::cursor().map_err(anyhow::Error::msg)?;
                let before = [old_x, old_y];
                ensure!(
                    unsafe { SetCursorPos(x, y) } != 0,
                    "The pointer could not be moved."
                );
                self.previous_pointer = Some((before, self.jump.displays.clone()));
                Ok(json!(before))
            }
            "desk.return" => {
                confirmed(request)?;
                let (before, saved) = self
                    .previous_pointer
                    .as_ref()
                    .context("Move the pointer first.")?;
                ensure!(
                    request["before"] == json!(before),
                    "The previous position changed."
                );
                ensure!(
                    Windows.displays().map_err(anyhow::Error::msg)? == *saved,
                    "Displays changed. Make a new jump."
                );
                ensure!(
                    unsafe { SetCursorPos(before[0], before[1]) } != 0,
                    "The pointer could not be moved."
                );
                self.previous_pointer = None;
                Ok(json!(true))
            }
            "desk.source" => {
                confirmed(request)?;
                let key = field(request, "tool")?;
                ensure!(
                    matches!(key, "orbit" | "mosaic"),
                    "Choose a switch or live crop action."
                );
                let w = self.snapshot(key)?.window(request)?;
                let current = Windows
                    .inspect(w.id)
                    .context("Window unavailable. Refresh the list.")?;
                ensure!(
                    w.title == current.title
                        && (key != "mosaic" || current.state != State::Minimized),
                    "The window changed. Refresh and review it again."
                );
                Ok(json!({"hwnd":w.id.handle,"pid":w.id.process,"title":w.title}))
            }
            "desk.apps" | "desk.launch" | "desk.register" | "desk.removeApp" => apps(op, request),
            _ => bail!("Unknown desktop action."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boards_store_geometry_not_window_identities_and_counters_are_opt_in() -> Result<()> {
        let mut draft = json!({"columns":2,"tiles":[
            {"label":"Chart","place":[0,0,49,100],"content":{"kind":"Crop","region":[10,20,90,80]}},
            {"label":"Today","content":{"kind":"Note","text":"Review","tone":"Accent","size":18}},
            {"label":"Clock","content":{"kind":"Clock","utc":true,"twelve":false,"seconds":true,"date":false}},
            {"label":"Counter","content":{"kind":"Load","metric":"Both","capacity":false}},
            {"label":"Break","content":{"kind":"Countdown","seconds":12}}
        ]});
        serde_json::from_value::<CropBoard>(draft.clone())?.validate()?;
        for (pointer, invalid) in [
            ("/tiles/0/place", json!([60, 0, 41, 100])),
            ("/tiles/1/content/size", json!(41)),
            ("/tiles/4/content/seconds", json!(0)),
        ] {
            let mut bad = draft.clone();
            *bad.pointer_mut(pointer).unwrap() = invalid;
            assert!(
                serde_json::from_value::<CropBoard>(bad)?
                    .validate()
                    .is_err()
            );
        }
        draft["tiles"][0]["content"]["region"] = json!([10, 20, 91, 80]);
        assert!(
            serde_json::from_value::<CropBoard>(draft.clone())?
                .validate()
                .is_err()
        );
        draft["tiles"][0]["content"]["hwnd"] = json!(1);
        assert!(serde_json::from_value::<CropBoard>(draft).is_err());
        assert!(boards("desk.saveBoard", &json!({"requested":true})).is_err());
        assert!(sample_load(&json!({"requested":true})).is_err());
        assert_eq!(usage([25, 70, 30], [0, 0, 0]), Some(75.));
        assert!(usage([25, 70, 30], [25, 70, 30]).is_none());
        Ok(())
    }
    #[test]
    fn weighted_layout_covers_negative_origin_and_rejects_overflow() -> Result<()> {
        let work = Bounds {
            x: -1001,
            y: -200,
            w: 1001,
            h: 800,
        };
        let zones = grid(&json!({"columns":"1:2","rows":"1:1","inset":0}))?.zones(work)?;
        assert_eq!(zones[0].w + zones[1].w, 1001);
        assert_eq!(zones[3].y, 200);
        assert_eq!(zones[1].x + zones[1].w, 0);
        assert!(grid(&json!({"columns":"1:0","rows":"1","inset":0})).is_err());
        let display = Display {
            work,
            handle: 0,
            primary: false,
        };
        assert_eq!(target(&display, &json!({"point":[1000,799]}))?, [-1, 599]);
        assert!(target(&display, &json!({"point":[1001,0]})).is_err());
        Ok(())
    }

    #[test]
    fn splitting_one_zone_preserves_other_cells_and_rounds_only_the_cut() -> Result<()> {
        let mut input = json!({"columns":"1:1","rows":"1","inset":0,
            "splits":[{"zone":1,"vertical":false,"percent":40},{"zone":2,"vertical":true,"percent":50}]});
        let work = Bounds {
            x: -1001,
            y: -2,
            w: 1001,
            h: 801,
        };
        let cells = grid(&input)?.zones(work)?;
        assert_eq!(coordinates(cells[0]), [-1001, -2, 500, 801]);
        assert_eq!(coordinates(cells[1]), [-501, -2, 501, 320]);
        assert_eq!(coordinates(cells[2]), [-501, 318, 250, 481]);
        assert_eq!(coordinates(cells[3]), [-251, 318, 251, 481]);
        input["splits"][0]["zone"] = json!(2);
        assert!(grid(&input).is_err());
        input["splits"][0]["zone"] = json!(1);
        input["splits"][0]["percent"] = json!(99);
        assert!(grid(&input)?.zones(work).is_err());
        Ok(())
    }
}
