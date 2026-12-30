use crate::{
    plan::{self, Row, Step},
    win::{self, Stamp},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use time::OffsetDateTime;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Action {
    pub source: PathBuf,
    pub target: PathBuf,
    original: Stamp,
    output: Stamp,
    digest: [u8; 32],
    original_digest: Option<[u8; 32]>,
}

impl Action {
    pub fn is_copy(&self) -> bool {
        self.original_digest.is_some()
    }

    fn reverse(&self) -> Result<()> {
        let parent = self.source.parent().context("Invalid original path")?;
        ensure!(
            self.target.starts_with(parent) && self.target != self.source,
            "Invalid history paths"
        );
        let _dirs = win::directories(self.target.parent().context("Invalid result path")?, false)?;
        let file = win::open(&self.target, true)?;
        ensure!(
            win::stamp(&file)? == self.output && hash(&file)? == self.digest,
            "Output was edited or replaced. Left untouched."
        );
        if let Some(digest) = self.original_digest {
            let source =
                win::open(&self.source, false).context("Original unavailable; keeping copy")?;
            ensure!(
                win::stamp(&source)? == self.original && hash(&source)? == digest,
                "Original changed; keeping copy"
            );
            win::delete_locked(&file)
        } else {
            win::move_locked(&file, &self.source)
        }
    }
}

fn hash(mut file: &File) -> Result<[u8; 32]> {
    file.rewind()?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().into())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    dir: PathBuf,
    pub label: String,
    pub records: Vec<(PathBuf, Action)>,
}

fn read_run(dir: PathBuf) -> Result<Run> {
    let _locks = win::directories(&dir, false)?;
    let time = dir
        .file_name()
        .and_then(|f| f.to_str())
        .context("Invalid run")?
        .parse::<i128>()?;
    let dt = OffsetDateTime::from_unix_timestamp_nanos(time)?;
    let label = format!(
        "{}  {:02}:{:02}:{:02} UTC",
        dt.date(),
        dt.hour(),
        dt.minute(),
        dt.second()
    );
    let mut records = vec![];
    for entry in fs::read_dir(&dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|s| s == "json") {
            let file = win::open(&path, false)?;
            ensure!(file.metadata()?.len() <= 32_768, "Oversized undo record");
            records.push((path, serde_json::from_reader(file)?));
        }
    }
    records.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(Run {
        dir,
        label,
        records,
    })
}

pub fn list(root: &Path) -> Result<Vec<Run>> {
    if !root.try_exists()? {
        return Ok(vec![]);
    }
    let _locks = win::directories(root, false)?;
    let mut runs = vec![];
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() && entry.file_name().to_string_lossy().parse::<u64>().is_ok()
        {
            let run = read_run(entry.path())?;
            if !run.records.is_empty() {
                runs.push(run);
            }
        }
    }
    runs.sort_unstable_by(|a, b| b.dir.cmp(&a.dir));
    Ok(runs)
}

fn apply_one(row: &Row, record: &Path) -> Result<()> {
    let parent = row.source.parent().context("Invalid source")?;
    let dest = row.target.parent().context("Invalid destination")?;
    ensure!(
        dest.starts_with(parent),
        "Destination left its source folder"
    );
    let _source_dirs = win::directories(parent, false)?;
    let source = win::open(&row.source, !row.is_copy())?;
    let original = win::stamp(&source)?;
    ensure!(Some(original) == row.stamp, "File changed since preview");
    let _target_dirs = win::directories(dest, true)?;
    let staged = if row.is_copy() {
        let mut temp = NamedTempFile::new_in(dest)?;
        if let Some(edit) = &row.clock {
            edit.render(&source, temp.as_file_mut())?;
        } else if let Some(edit) = &row.image {
            edit.render(&source, temp.as_file_mut())?;
        }
        temp.as_file().sync_all()?;
        Some(temp.into_temp_path())
    } else {
        None
    };
    let (output, digest) = if let Some(temp) = &staged {
        let image = win::open(temp, false)?;
        (win::stamp(&image)?, hash(&image)?)
    } else {
        (original, hash(&source)?)
    };
    let action = Action {
        source: row.source.clone(),
        target: row.target.clone(),
        original,
        output,
        digest,
        original_digest: staged.as_ref().map(|_| hash(&source)).transpose()?,
    };
    // Each file gets its own durable intent before publication. Even after a
    // crash, undo requires the exact expected file identity, metadata and bytes.
    let mut journal = NamedTempFile::new_in(record.parent().unwrap())?;
    serde_json::to_writer(&mut journal, &action)?;
    journal.as_file().sync_all()?;
    journal.persist_noclobber(record)?;
    let result = if let Some(temp) = staged {
        temp.persist_noclobber(&row.target).map_err(Into::into)
    } else {
        win::move_locked(&source, &row.target)
    };
    if result.is_err() {
        fs::remove_file(record).context("Could not clear a failed change from history")?;
    }
    result
}

#[derive(Debug, Default)]
pub struct Report {
    pub done: usize,
    pub errors: Vec<String>,
    pub stopped: bool,
}

impl Report {
    fn record(&mut self, result: Result<()>, path: &Path) {
        match result {
            Ok(()) => self.done += 1,
            Err(error) => self.errors.push(format!("{}: {error:#}", path.display())),
        }
    }
}

pub fn apply(
    root: &Path,
    rows: &[Row],
    steps: &[Step],
    mut progress: impl FnMut(usize, usize, &Path) -> bool,
) -> Result<Report> {
    ensure!(
        !rows.iter().any(|r| r.issue.is_some()),
        "Resolve all preview conflicts first"
    );
    let paths: Vec<_> = rows.iter().map(|r| r.source.clone()).collect();
    ensure!(
        rows == plan::preview(&paths, steps),
        "Preview changed. Review the refreshed list."
    );
    let count = rows.iter().filter(|r| r.changed()).count();
    ensure!(count > 0, "Nothing to change");
    let _history = win::directories(root, true)?;
    let dir = root.join(OffsetDateTime::now_utc().unix_timestamp_nanos().to_string());
    fs::create_dir(&dir)?;
    let mut report = Report::default();
    {
        let _locks = win::directories(&dir, false)?;
        for (index, row) in rows.iter().filter(|r| r.changed()).enumerate() {
            if !progress(index, count, &row.source) {
                report.stopped = true;
                break;
            }
            report.record(
                apply_one(row, &dir.join(format!("{index:06}.json"))),
                &row.source,
            );
        }
    }
    if report.done == 0 {
        let _ = fs::remove_dir(dir);
    }
    Ok(report)
}

pub fn undo(
    run: &Run,
    forget_only: bool,
    mut progress: impl FnMut(usize, usize, &Path) -> bool,
) -> Result<Report> {
    let mut report = Report::default();
    {
        let _locks = win::directories(&run.dir, false)?;
        ensure!(
            read_run(run.dir.clone())? == *run,
            "History changed. Refresh first."
        );
        for (i, (record, action)) in run.records.iter().rev().enumerate() {
            if !progress(i, run.records.len(), &action.target) {
                report.stopped = true;
                break;
            }
            let result = if forget_only {
                Ok(())
            } else {
                action.reverse()
            };
            report.record(
                result.and_then(|_| {
                    fs::remove_file(record).context("Could not clear the undo record")
                }),
                &action.target,
            );
        }
    }
    if report.done == run.records.len() {
        let _ = fs::remove_dir(&run.dir);
    }
    Ok(report)
}
