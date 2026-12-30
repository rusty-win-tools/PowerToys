use crate::{desk::*, restore::*};
use anyhow::{Result, bail};
use std::cell::{Cell, RefCell};

fn display(id: &str, x: i32, width: i32) -> Display {
    Display {
        id: id.into(),
        name: format!("Screen {id}"),
        bounds: Rect {
            x,
            y: 0,
            w: width,
            h: 1040,
        },
        work: Rect {
            x,
            y: 0,
            w: width,
            h: 1000,
        },
        primary: x == 0,
    }
}

fn fixture() -> Desk {
    Desk {
        time: "2026-01-05 10:00".into(),
        displays: vec![display("laptop", 0, 1200), display("studio", -2000, 2000)],
        windows: vec![Window {
            path: r"C:\Example\Draw.exe".into(),
            class: "Canvas".into(),
            title: "Lake".into(),
            display: "studio".into(),
            rect: Rect {
                x: 500,
                y: 100,
                w: 1200,
                h: 500,
            },
            state: State::Normal,
            handle: 101,
            pid: 7,
        }],
        audio: Some(vec![Endpoint {
            id: "headphones".into(),
            name: "USB audio".into(),
            output: true,
            roles: vec!["media".into()],
            level: Some(25),
            muted: Some(false),
        }]),
        devices: Some(vec![Peripheral {
            id: "input-a".into(),
            name: "Pen".into(),
            class: "HIDClass".into(),
        }]),
    }
}

fn moved() -> Desk {
    let mut live = fixture();
    live.windows[0].display = "laptop".into();
    live.windows[0].rect.x = 0;
    live
}

fn changes(saved: &Desk, live: &Desk) -> Vec<Change> {
    differences(saved, live, None, false)
        .into_iter()
        .filter_map(|r| r.action)
        .collect()
}

#[test]
fn persisted_snapshot_rebinds_to_live_window_not_a_process_id() {
    let bytes = serde_json::to_vec(&fixture()).unwrap();
    let saved: Desk = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved.windows[0].handle, 0);
    let mut live = moved();
    live.windows[0].handle = 404;
    live.windows[0].pid = 28;
    let actions = changes(&saved, &live);
    let Change::Place { target, .. } = &actions[0] else {
        panic!()
    };
    assert_eq!((target.pid, target.handle), (28, 404));
    assert_eq!(target.display, "studio");
    live.windows[0].path = r"D:\Another\Draw.exe".into();
    assert!(changes(&saved, &live).is_empty());
}

#[test]
fn match_is_unique_or_explicit_and_rollback_is_strict() {
    let saved = fixture();
    let mut live = moved();
    live.windows[0].title = "New document".into();
    let rows = differences(&saved, &live, None, false);
    assert!(rows[0].action.is_some() && !rows[0].selected);
    assert!(
        differences(&saved, &live, None, true)
            .iter()
            .all(|r| r.action.is_none())
    );
    live.windows.push(moved().windows.remove(0));
    assert_eq!(changes(&saved, &live).len(), 1);
    live.windows[0].title = "Lake".into();
    assert!(changes(&saved, &live).is_empty());
    live.windows.pop();
    live.windows[0].state = State::Minimized;
    assert!(changes(&saved, &live).is_empty());
}

#[test]
fn scales_local_placement_after_monitor_reorder_and_mode_change() {
    let mut live = moved();
    live.displays[1] = display("studio", 1200, 1000);
    live.displays[1].work.h = 800;
    live.displays.reverse();
    let actions = changes(&fixture(), &live);
    let Change::Place { target, .. } = &actions[0] else {
        panic!()
    };
    assert_eq!(target.display, "studio");
    assert_eq!(
        target.rect,
        Rect {
            x: 250,
            y: 80,
            w: 600,
            h: 400
        }
    );
}

#[test]
fn unchanged_snapped_borders_do_not_trigger_a_restore() {
    let mut current = fixture();
    current.windows[0].rect.x = -8;
    current.windows[0].rect.w = 2016;
    assert!(differences(&current, &current, None, false).is_empty());
    let mut moved = current.clone();
    moved.windows[0].rect.x = 40;
    let operations = changes(&current, &moved);
    let Change::Place { target, .. } = &operations[0] else {
        panic!()
    };
    assert_eq!((target.rect.x, target.rect.w), (0, 2000));
}

#[test]
fn missing_panel_fallback_is_never_implicit_and_clamps_oversize_windows() {
    let mut saved = fixture();
    saved.windows[0].rect = Rect {
        x: -90,
        y: 400,
        w: 3000,
        h: 820,
    };
    let mut live = moved();
    live.displays.pop();
    assert!(changes(&saved, &live).is_empty());
    let rows = differences(&saved, &live, Some("laptop"), false);
    let Some(Change::Place { target, .. }) = &rows[0].action else {
        panic!()
    };
    assert!(!rows[0].selected);
    assert_eq!(
        target.rect,
        Rect {
            x: 0,
            y: 180,
            w: 1200,
            h: 820
        }
    );
    assert!(rows.iter().any(|r| r.detail.contains("unavailable")));
}

#[test]
fn missed_inventory_is_unknown_but_reappearing_device_is_recognized() {
    let saved = fixture();
    let mut offline = saved.clone();
    offline.devices = None;
    offline.audio = None;
    assert!(connections(&offline, &saved, &[]).is_empty());
    assert!(
        differences(&saved, &offline, None, false)
            .iter()
            .all(|r| r.label.contains("not checked"))
    );
    offline.devices = Some(vec![]);
    let library = vec![Snapshot {
        name: "Office".into(),
        desk: saved.clone(),
    }];
    assert!(connections(&offline, &saved, &library)[0].contains("Office"));
    assert!(connections(&saved, &offline, &library)[0].contains("no longer"));
}

#[test]
fn playback_requires_same_output_and_manual_selection() {
    let saved = fixture();
    let mut live = fixture();
    let a = &mut live.audio.as_mut().unwrap()[0];
    a.level = Some(10);
    a.muted = Some(true);
    let rows = differences(&saved, &live, None, false);
    assert!(matches!(
        rows[0].action,
        Some(Change::Level { value: 25, .. })
    ));
    assert!(rows.iter().all(|r| !r.selected));
    live.audio.as_mut().unwrap()[0].output = false;
    assert!(changes(&saved, &live).is_empty());
    live.audio.as_mut().unwrap()[0].id = "similar model".into();
    live.audio.as_mut().unwrap()[0].output = true;
    assert!(changes(&saved, &live).is_empty());
}

struct FixtureMachine {
    desk: RefCell<Desk>,
    calls: Cell<u32>,
}

impl Machine for FixtureMachine {
    fn scan(&self) -> Result<Scan> {
        Ok(Scan {
            desk: self.desk.borrow().clone(),
            warnings: vec![],
        })
    }
    fn apply(&self, operation: &Change, _: &[Display]) -> Result<()> {
        self.calls.set(self.calls.get() + 1);
        match operation {
            Change::Place { target, .. } => self.desk.borrow_mut().windows[0] = *target.clone(),
            Change::Level { .. } => bail!("output disconnected"),
        }
        Ok(())
    }
    fn settle(&self) {}
}

#[test]
fn interrupted_restore_has_a_scoped_retryable_undo_point() {
    let mut live = moved();
    live.audio.as_mut().unwrap()[0].level = Some(60);
    let machine = FixtureMachine {
        desk: live.clone().into(),
        calls: Cell::new(0),
    };
    let mut point = None;
    let report = execute(
        &machine,
        &live.displays,
        &changes(&fixture(), &live),
        |snapshot| {
            assert_eq!(machine.calls.get(), 0);
            point = Some(snapshot.clone());
            Ok(())
        },
    )
    .unwrap();
    assert!(report.messages[0].contains("1 of 2"));
    assert!(report.messages.iter().any(|m| m.contains("disconnected")));
    let point = point.unwrap();
    assert!(point.devices.is_none());
    let now = report.scan.unwrap().desk;
    let inverse = differences(&point, &now, None, true)
        .into_iter()
        .filter_map(|r| r.action)
        .collect::<Vec<_>>();
    assert_eq!(inverse.len(), 1);
    execute(&machine, &now.displays, &inverse, |_| Ok(())).unwrap();
    assert_eq!(*machine.desk.borrow(), live);
}

#[test]
fn stale_review_or_unwritable_backup_cannot_move_a_window() {
    let live = moved();
    let actions = changes(&fixture(), &live);
    let machine = FixtureMachine {
        desk: live.clone().into(),
        calls: Cell::new(0),
    };
    assert!(execute(&machine, &live.displays, &actions, |_| bail!("disk full")).is_err());
    machine.desk.borrow_mut().windows[0].rect.y += 50;
    assert!(execute(&machine, &live.displays, &actions, |_| panic!()).is_err());
    machine.desk.borrow_mut().displays.reverse();
    assert!(execute(&machine, &live.displays, &actions, |_| panic!()).is_err());
    assert_eq!(machine.calls.get(), 0);
}
