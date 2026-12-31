use crate::media::{EXTENSIONS, Settings};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
};
use tempfile::{NamedTempFile, TempPath};

#[derive(Default)]
pub struct Plan {
    pub settings: Settings,
    pub folder: Option<PathBuf>,
}

#[derive(Debug)]
pub struct Export {
    pub path: PathBuf,
    pub bytes: u64,
    pub details: String,
}

#[derive(Default)]
pub struct Progress {
    canceled: AtomicBool,
    percent: AtomicU8,
}

impl Progress {
    pub fn cancel(&self) {
        self.canceled.store(true, Ordering::Relaxed);
    }

    pub fn canceled(&self) -> bool {
        self.canceled.load(Ordering::Relaxed)
    }

    pub(crate) fn check(&self) -> Result<()> {
        ensure!(!self.canceled(), "Canceled");
        Ok(())
    }

    pub fn percent(&self) -> u8 {
        self.percent.load(Ordering::Relaxed)
    }

    pub(crate) fn at(&self, _stage: &str, percent: u8) -> Result<()> {
        self.percent.store(percent, Ordering::Relaxed);
        self.check()
    }
}

pub(crate) fn input_size(path: &Path) -> Result<u64> {
    let extension = path.extension().context("Missing image extension.")?;
    ensure!(
        EXTENSIONS
            .iter()
            .any(|ext| extension.eq_ignore_ascii_case(ext)),
        "Choose a supported still image."
    );
    let metadata = path.symlink_metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() > 0,
        "Choose a non-empty local image."
    );
    Ok(metadata.len())
}

impl Plan {
    pub(crate) fn stage(&self, source: &Path) -> Result<NamedTempFile> {
        let folder = self
            .folder
            .as_deref()
            .or_else(|| source.parent())
            .context("Missing output folder.")?;
        Ok(tempfile::Builder::new()
            .prefix(".rusty-")
            .suffix(&format!(".{}", self.settings.extension()))
            .tempfile_in(folder)?)
    }
}

pub(crate) fn publish(
    mut staged: TempPath,
    source: &Path,
    details: String,
    progress: &Progress,
) -> Result<Export> {
    let bytes = fs::metadata(&staged)?.len();
    ensure!(bytes > 0, "The encoder did not produce an image.");
    let stem = source.file_stem().context("Missing source name.")?;
    let extension = staged
        .extension()
        .context("Missing output format.")?
        .to_owned();
    for index in 1..=10_000 {
        progress.check()?;
        let mut name = stem.to_owned();
        name.push(" - converted");
        if index > 1 {
            name.push(format!(" ({index})"));
        }
        name.push(".");
        name.push(&extension);
        let path = staged.with_file_name(name);
        match staged.persist_noclobber(&path) {
            Ok(()) => {
                return Ok(Export {
                    path,
                    bytes,
                    details,
                });
            }
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => staged = error.path,
            Err(error) => return Err(error.error).context("Could not save the new copy."),
        }
    }
    bail!("Too many copies with this name. Choose another folder.")
}
