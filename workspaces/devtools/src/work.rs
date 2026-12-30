use crate::tools::{CANCELLED, EDIT_LIMIT, FILE_LIMIT, FileInput, Input, Output, Request, Tool};
use pulse_ui::{Latest, egui};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf, Prefix},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

pub enum Task {
    Run(Request),
    Open {
        path: PathBuf,
        second: bool,
    },
    Save {
        path: PathBuf,
        output: Arc<Output>,
        png: bool,
    },
}

pub enum Completed {
    Result(Arc<Output>),
    Text {
        text: String,
        second: bool,
        bom: bool,
    },
    Bytes(FileInput),
    Saved,
}

pub struct Job {
    pub tool: &'static Tool,
    pub label: &'static str,
    pub started: Instant,
    stop: Arc<AtomicBool>,
}

impl Job {
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn cancelling(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

type Outcome = Result<Completed, String>;

pub struct Worker {
    inbox: Arc<Latest<Outcome>>,
    pub job: Option<Job>,
}

impl Worker {
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            inbox: Latest::new(ctx),
            job: None,
        }
    }

    pub fn start(&mut self, tool: &'static Tool, task: Task) -> Result<(), String> {
        if self.job.is_some() {
            return Err("Wait for the current operation to finish or cancel it.".into());
        }
        let label = match &task {
            Task::Run(_) => "Running",
            Task::Open { .. } => "Opening",
            Task::Save { .. } => "Saving",
        };
        let job = Job {
            tool,
            label,
            started: Instant::now(),
            stop: Arc::default(),
        };
        let stop = job.stop.clone();
        let inbox = self.inbox.clone();
        std::thread::Builder::new()
            .name("tool-work".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let result =
                    std::panic::catch_unwind(|| execute(tool, task, stop)).unwrap_or_else(|_| {
                        Err(
                            "This operation failed unexpectedly. Try a smaller or simpler input."
                                .into(),
                        )
                    });
                inbox.post(result);
            })
            .map_err(|e| format!("Could not start the worker: {e}"))?;
        self.job = Some(job);
        Ok(())
    }

    pub fn take(&mut self) -> Option<(Job, Outcome)> {
        let result = self.inbox.take()?;
        Some((self.job.take()?, result))
    }
}

fn execute(tool: &Tool, task: Task, stop: Arc<AtomicBool>) -> Outcome {
    match task {
        Task::Run(mut request) => {
            request.stop = stop;
            tool.run(&request)
                .map(|out| Completed::Result(Arc::new(out)))
        }
        Task::Open { path, second } => open(&path, tool.input == Input::TextOrFile, second, &stop),
        Task::Save { path, output, png } => {
            let bytes = if png {
                output.png.as_deref().ok_or("There is no PNG to save.")?
            } else {
                output
                    .binary
                    .as_deref()
                    .unwrap_or_else(|| output.text.as_bytes())
            };
            save_new(&path, bytes, &stop)?;
            Ok(Completed::Saved)
        }
    }
}

fn validate_path(path: &Path) -> Result<(), String> {
    if path.components().any(|c| match c {
        Component::Prefix(p) => !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        Component::Normal(s) => s.to_string_lossy().contains(':'),
        _ => false,
    }) {
        return Err("Select a local file, not a network share, device or alternate stream.".into());
    }
    Ok(())
}

fn check(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) {
        Err(CANCELLED.into())
    } else {
        Ok(())
    }
}

fn open(path: &Path, as_bytes: bool, second: bool, stop: &AtomicBool) -> Outcome {
    check(stop)?;
    validate_path(path)?;
    let mut file = File::open(path).map_err(|e| format!("Could not open this file: {e}"))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("Could not read file information: {e}"))?;
    if !meta.is_file() {
        return Err("Please select a regular file.".into());
    }
    let (max, too_large) = if as_bytes {
        (FILE_LIMIT, "Choose a file no larger than 16 MiB.")
    } else {
        (
            EDIT_LIMIT,
            "Choose a UTF-8 document no larger than 128 KiB.",
        )
    };
    if meta.len() > max as u64 {
        return Err(too_large.into());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    let mut buffer = [0; 64 * 1024];
    loop {
        check(stop)?;
        let n = file
            .read(&mut buffer)
            .map_err(|e| format!("Could not read: {e}"))?;
        if n == 0 {
            break;
        }
        if bytes.len() + n > max {
            return Err(too_large.into());
        }
        bytes.extend_from_slice(&buffer[..n]);
    }
    check(stop)?;
    if as_bytes {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Ok(Completed::Bytes(FileInput {
            name,
            data: bytes.into(),
        }))
    } else {
        let mut text = String::from_utf8(bytes)
            .map_err(|_| "Not valid UTF-8. Try Base64 files or Hex inspector for raw bytes.")?;
        if text.contains('\0') {
            return Err(
                "This file contains null bytes. Use Hex inspector for binary files.".into(),
            );
        }
        let bom = text.starts_with('\u{feff}');
        if bom {
            text.drain(..3);
        }
        Ok(Completed::Text { text, second, bom })
    }
}

fn save_new(path: &Path, data: &[u8], stop: &AtomicBool) -> Result<(), String> {
    check(stop)?;
    validate_path(path)?;
    // Never truncate an existing file, even if it appeared after the save dialog closed.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "That name is already in use. Save again with a new filename.".to_owned()
            } else {
                format!("Could not create the export: {e}")
            }
        })?;
    let result = (|| {
        for bytes in data.chunks(64 * 1024) {
            check(stop)?;
            file.write_all(bytes)
                .map_err(|e| format!("Could not write the export: {e}"))?;
        }
        file.sync_all()
            .map_err(|e| format!("Could not finish the export: {e}"))
    })();
    drop(file);
    if let Err(error) = result {
        fs::remove_file(path)
            .map_err(|e| format!("{error}. Could not remove the partial export: {e}"))?;
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    fn fixture() -> Fixture {
        Fixture(PathBuf::from("src").join(format!("fixture-{}.bin", uuid::Uuid::new_v4())))
    }

    #[test]
    fn export_does_not_overwrite_and_file_mode_preserves_bom() {
        let path = fixture();
        let flag = AtomicBool::new(false);
        let data = "\u{feff}café\r\n".as_bytes();
        save_new(&path.0, data, &flag).unwrap();
        assert!(save_new(&path.0, b"unrelated", &flag).is_err());
        let Completed::Bytes(bytes) = open(&path.0, true, false, &flag).unwrap() else {
            panic!()
        };
        assert_eq!(&*bytes.data, data);
        let Completed::Text { text, second, bom } = open(&path.0, false, true, &flag).unwrap()
        else {
            panic!()
        };
        assert_eq!(text, "café\r\n");
        assert!(second && bom);
    }

    #[test]
    fn invalid_or_oversized_text_requires_explicit_byte_mode() {
        let flag = AtomicBool::new(false);
        for data in [vec![0xff, 0xfe], vec![b'x'; EDIT_LIMIT + 1], vec![0]] {
            let path = fixture();
            save_new(&path.0, &data, &flag).unwrap();
            assert!(open(&path.0, false, false, &flag).is_err());
            assert!(open(&path.0, true, false, &flag).is_ok());
        }
    }

    #[test]
    fn cancelled_export_creates_nothing_and_unc_is_rejected() {
        let path = fixture();
        assert!(save_new(&path.0, b"file", &AtomicBool::new(true)).is_err());
        assert!(!path.0.exists());
        assert!(validate_path(Path::new(r"\\example.invalid\share\input")).is_err());
    }
}
