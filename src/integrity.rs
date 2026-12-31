use anyhow::{Result, ensure};
use pulse_ui::{self as p, Shell, egui::*};
use sha2::{Digest, Sha256, Sha512};
use std::{
    fs::File,
    io::Read,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

fn hash<H: Digest>(path: &PathBuf, stop: &AtomicBool, total: &AtomicU64) -> Result<String> {
    let mut f = File::open(path)?;
    let initial = f.metadata()?;
    ensure!(initial.is_file(), "Choose a regular file.");
    let mut hash = H::new();
    let mut buf = vec![0; 256 * 1024];
    let mut read = 0;
    loop {
        ensure!(!stop.load(Ordering::Relaxed), "Canceled");
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        read += n as u64;
        ensure!(read <= initial.len(), "File changed during reading.");
        hash.update(&buf[..n]);
        total.fetch_add(n as u64, Ordering::Relaxed);
    }
    ensure!(
        read == initial.len() && initial.modified()? == f.metadata()?.modified()?,
        "File changed during reading."
    );
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

type Row = (PathBuf, Result<String>);
struct Task {
    rx: mpsc::Receiver<Row>,
    stop: Arc<AtomicBool>,
    bytes: Arc<AtomicU64>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Check {
    active: Option<Task>,
    paths: Vec<PathBuf>,
    rows: Vec<Row>,
    large: bool,
    expected: String,
}

impl Check {
    pub fn open(&mut self, ctx: &Context, paths: &[PathBuf]) -> Result<()> {
        ensure!(
            self.active.is_none(),
            "Wait for the active batch to finish or cancel it."
        );
        ensure!(
            !paths.is_empty() && paths.len() <= 256,
            "Choose between 1 and 256 files per batch."
        );
        self.paths = paths.to_vec();
        self.start(ctx);
        Ok(())
    }

    fn start(&mut self, ctx: &Context) {
        if self.paths.is_empty() || self.active.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let bytes = Arc::new(AtomicU64::new(0));
        let paths = self.paths.clone();
        let large = self.large;
        self.rows.clear();
        self.active = Some(Task {
            rx,
            stop: stop.clone(),
            bytes: bytes.clone(),
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for path in paths {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let result = if large {
                    hash::<Sha512>(&path, &stop, &bytes)
                } else {
                    hash::<Sha256>(&path, &stop, &bytes)
                };
                if tx.send((path, result)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
    }

    pub fn show(&mut self, ui: &mut Ui, shell: &mut Shell) {
        let t = shell.t;
        if let Some(job) = &self.active {
            loop {
                match job.rx.try_recv() {
                    Ok(row) => self.rows.push(row),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.active = None;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        if let Some(task) = &self.active {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!(
                    "{} of {}    {} processed",
                    self.rows.len(),
                    crate::library::file_count(self.paths.len()),
                    p::bytes(task.bytes.load(Ordering::Relaxed))
                ));
                if ui.button("Cancel").clicked() {
                    task.stop.store(true, Ordering::Relaxed);
                }
            });
        } else {
            let mut files = p::dropped(ui.ctx());
            ui.horizontal_wrapped(|ui| {
                let before = self.large;
                ui.selectable_value(&mut self.large, false, "SHA-256");
                ui.selectable_value(&mut self.large, true, "SHA-512");
                if self.large != before {
                    self.rows.clear();
                }
                if p::primary(ui, t, "Choose files").clicked()
                    && let Some(set) = rfd::FileDialog::new().pick_files()
                {
                    files = set;
                }
                if !self.paths.is_empty() {
                    if ui.button("Recalculate").clicked() {
                        self.start(ui.ctx());
                    }
                    if ui.button("Clear").clicked() {
                        self.paths.clear();
                        self.rows.clear();
                        self.expected.clear();
                    }
                }
            });
            if !files.is_empty()
                && let Err(e) = self.open(ui.ctx(), &files)
            {
                shell.notice(e.to_string());
            }
        }
        p::panel(ui, t, |ui| {
            ui.label("Paste one expected digest to find matching files. Drop files to calculate a new set.");
            ui.add(
                TextEdit::singleline(&mut self.expected)
                    .font(TextStyle::Monospace)
                    .char_limit(512)
                    .desired_width(f32::INFINITY)
                    .hint_text("Expected checksum (optional)"),
            );
            let target = self.expected.split_whitespace().next().unwrap_or_default();
            if !target.is_empty()
                && (target.len() != if self.large { 128 } else { 64 }
                    || !target.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                ui.colored_label(
                    t.warning,
                    "Expected value isn't a full hexadecimal digest for this algorithm.",
                );
            }
            for (path, row) in &self.rows {
                ui.separator();
                ui.add(Label::new(path.display().to_string()).truncate())
                    .on_hover_text(path.display().to_string());
                match row {
                    Err(e) => {
                        ui.colored_label(t.danger, format!("{e:#}"));
                    }
                    Ok(hex) => {
                        ui.horizontal_wrapped(|ui| {
                            if !target.is_empty() {
                                if target.eq_ignore_ascii_case(hex) {
                                    ui.colored_label(t.series[0], "Match");
                                } else {
                                    ui.colored_label(t.danger, "Mismatch");
                                }
                            }
                            if ui.small_button("Copy").clicked() {
                                ui.ctx().copy_text(hex.clone());
                            }
                            ui.add(Label::new(RichText::new(hex).monospace()).wrap());
                        });
                    }
                }
            }
        });
        if self.active.is_none()
            && !self.rows.is_empty()
            && ui.button("Save successful checksums").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .set_file_name(if self.large {
                    "SHA512SUMS.txt"
                } else {
                    "SHA256SUMS.txt"
                })
                .save_file()
        {
            let listing = self
                .rows
                .iter()
                .filter_map(|(p, v)| v.as_ref().ok().map(|s| format!("{s}  {}\n", p.display())))
                .collect::<String>();
            if listing.is_empty() {
                shell.notice("No successful file hashes to save.");
            } else if let Err(e) = crate::documents::write_new(&path, listing) {
                shell.notice(format!("{e:#}"));
            } else {
                shell.notice("Saved the checksum list.");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canceled_stream_never_returns_a_partial_checksum() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("file");
        std::fs::write(&f, vec![5; 300_000]).unwrap();
        let bytes = AtomicU64::new(0);
        assert!(hash::<Sha256>(&f, &AtomicBool::new(true), &bytes).is_err());
        assert_eq!(
            hash::<Sha256>(&f, &AtomicBool::new(false), &bytes).unwrap(),
            format!("{:x}", Sha256::digest(vec![5; 300_000]))
        );
        assert_eq!(bytes.load(Ordering::Relaxed), 300_000);
    }
}
