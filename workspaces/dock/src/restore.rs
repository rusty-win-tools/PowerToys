use crate::desk::{Change, Desk, Display, Snapshot};
use anyhow::{Context, Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{fs, io, path::Path};

pub const LIBRARY: &str = "desks.json";
pub const RECOVERY: &str = "restore-point.json";
const LIMIT: u64 = 16 * 1024 * 1024;

pub fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(
        bytes.len() as u64 <= LIMIT,
        "Storage limit reached. Remove an old desk first."
    );
    pulse_ui::save(path, bytes).context("Could not save local data")
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        file.metadata()?.len() <= LIMIT,
        "File is larger than 16 MiB."
    );
    Ok(Some(serde_json::from_reader(io::BufReader::new(file))?))
}

pub fn library(dir: &Path) -> Result<Vec<Snapshot>> {
    let snapshots = read::<Vec<Snapshot>>(&dir.join(LIBRARY))?.unwrap_or_default();
    for s in &snapshots {
        s.desk.validate()?;
    }
    Ok(snapshots)
}

pub fn recovery(dir: &Path) -> Result<Option<Desk>> {
    let desk = read::<Desk>(&dir.join(RECOVERY))?;
    if let Some(d) = &desk {
        d.validate()?;
    }
    Ok(desk)
}

#[derive(Debug)]
pub struct Scan {
    pub desk: Desk,
    pub warnings: Vec<String>,
}

pub trait Machine {
    fn scan(&self) -> Result<Scan>;
    fn apply(&self, operation: &Change, displays: &[Display]) -> Result<()>;
    fn settle(&self);
}

fn checkpoint(desk: &Desk, changes: &[Change]) -> Result<Desk> {
    ensure!(!changes.is_empty(), "Select at least one change.");
    let mut windows = vec![];
    let mut levels = vec![];
    for op in changes {
        let valid = match op {
            Change::Place { before, .. } => {
                windows.push(before.as_ref().clone());
                desk.windows.contains(before)
            }
            Change::Level { before, .. } => {
                levels.push(before.clone());
                before.output && desk.audio.as_ref().is_some_and(|a| a.contains(before))
            }
        };
        ensure!(
            valid,
            "{} changed since review. Scan and review again.",
            op.name()
        );
    }
    Ok(Desk {
        time: desk.time.clone(),
        displays: desk.displays.clone(),
        windows,
        audio: (!levels.is_empty()).then_some(levels),
        devices: None,
    })
}

#[derive(Debug)]
pub struct Report {
    pub scan: Option<Scan>,
    pub messages: Vec<String>,
}

pub fn execute(
    machine: &impl Machine,
    displays: &[Display],
    changes: &[Change],
    save_point: impl FnOnce(&Desk) -> Result<()>,
) -> Result<Report> {
    let current = machine.scan()?.desk;
    ensure!(
        current.displays == displays,
        "Display arrangement changed. Scan and review again."
    );
    let point = checkpoint(&current, changes)?;
    save_point(&point).context("No changes made: could not secure the restore point")?;
    let mut messages = vec![];
    let mut submitted = vec![];
    for operation in changes {
        match machine.apply(operation, displays) {
            Ok(()) => submitted.push(operation),
            Err(e) => messages.push(format!("Skipped {}: {e:#}", operation.name())),
        }
    }
    machine.settle();
    let scan = match machine.scan() {
        Ok(scan) => Some(scan),
        Err(e) => {
            messages.push(format!("Could not verify the result: {e:#}. Scan again."));
            None
        }
    };
    let mut confirmed = 0;
    for op in submitted {
        if scan.as_ref().is_some_and(|s| op.confirmed(&s.desk)) {
            confirmed += 1;
        } else {
            messages.push(format!(
                "Not confirmed: {}. The app or device may have adjusted the request. Rescan.",
                op.name()
            ));
        }
    }
    messages.insert(
        0,
        format!(
            "Verified {confirmed} of {} requested changes.",
            changes.len()
        ),
    );
    Ok(Report { scan, messages })
}
