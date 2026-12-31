use super::{confirmed, field, files, requested, thumbnail};
use anyhow::{Context, Result, bail, ensure};
use image::{ImageFormat, ImageReader, Rgba, RgbaImage};
use rusty_powertoys_engine::{local, win};
use rusty_vision::{
    Plan, Progress,
    media::{self, Format, Settings, Size},
};
use serde_json::{Value, json};
use std::{
    io::BufReader,
    path::{Path, PathBuf},
    sync::Arc,
    thread::{self, JoinHandle},
};

pub fn supported(path: &Path, length: u64) -> bool {
    (1..=256 * 1024 * 1024).contains(&length)
        && path.extension().is_some_and(|ext| {
            media::EXTENSIONS
                .iter()
                .any(|name| ext.eq_ignore_ascii_case(name))
        })
}

pub fn check_file(path: &Path) -> Result<win::Stamp> {
    let _parents = local::parents(path)?;
    let _source = local::open(path, false, false)?;
    let file = win::open(path, false)?;
    let stamp = win::stamp(&file)?;
    ensure!(
        supported(path, stamp.size),
        "Choose a still image up to 256 MiB."
    );
    let format = if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jfif"))
    {
        ImageFormat::Jpeg
    } else {
        ImageFormat::from_path(path)?
    };
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    ensure!(
        reader.format() == Some(format),
        "The image and extension disagree."
    );
    Ok(stamp)
}

fn plan(request: &Value) -> Result<Plan> {
    let format = match field(request, "format")? {
        "PNG" => Format::Png,
        "JPEG" => Format::Jpeg,
        "WebP" => Format::WebP,
        "BMP" => Format::Bmp,
        "TIFF" => Format::Tiff,
        _ => bail!("Choose an output format."),
    };
    let size = match field(request, "size")? {
        "Original" => Size::Original,
        "Long edge" => Size::Edge,
        "Fit box" => Size::Box,
        _ => bail!("Choose how to size the copies."),
    };
    let dimension = |key: &str| -> Result<u32> {
        let value: u32 = serde_json::from_value(request[key].clone())?;
        ensure!(
            (1..=media::MAX_SIDE).contains(&value),
            "Choose 1-16,384 pixels."
        );
        Ok(value)
    };
    let quality: u8 = serde_json::from_value(request["quality"].clone())?;
    ensure!((1..=100).contains(&quality), "Choose JPEG quality 1-100.");
    let matte = field(request, "matte")?;
    ensure!(
        matches!(matte, "Black" | "White") || (matte == "Keep alpha" && format.supports_alpha()),
        "Choose a white or black background for this format."
    );
    let folder: Option<PathBuf> = serde_json::from_value(request["folder"].clone())?;
    if let Some(path) = &folder {
        files::check(path, true)?;
    }
    Ok(Plan {
        folder,
        settings: Settings {
            format,
            size,
            width: dimension("width")?,
            height: dimension("height")?,
            quality,
            compress_png: request["compress"] == true,
            keep_alpha: matte == "Keep alpha",
            black: matte == "Black",
        },
    })
}

struct Review {
    inputs: Vec<(PathBuf, win::Stamp)>,
    plan: Plan,
    reviewed: usize,
    written: usize,
}

impl Review {
    fn next(&mut self, write: bool, progress: &Progress) -> Result<Value> {
        let count = self.inputs.len();
        ensure!(
            !write || self.reviewed == count,
            "Review all images before converting."
        );
        let index = if write { self.written } else { self.reviewed };
        let (path, expected) = self.inputs.get(index).context("All images processed.")?;
        let _parents = local::parents(path)?;
        let _source = local::open(path, false, false)?;
        // Keep the checked source open without write/delete sharing across the codec's own open.
        let file = win::open(path, false)?;
        ensure!(
            win::stamp(&file)? == *expected,
            "An image changed. Review the selection again."
        );
        if write {
            let _directory = self
                .plan
                .folder
                .as_ref()
                .map(|folder| local::parents(&folder.join("copy")))
                .transpose()?;
            let export = media::convert(path, &self.plan, progress)?;
            self.written += 1;
            return Ok(json!({"path":export.path,"bytes":export.bytes,"details":export.details}));
        }
        let source = media::inspect(path, progress)?;
        let buffer = source.pixels.as_ref().context("Preview unavailable.")?;
        let [width, height] = buffer.size;
        let matte = self.plan.settings.matte();
        let picture = RgbaImage::from_fn(width as u32, height as u32, |x, y| {
            let [r, g, b, alpha] = buffer.pixels[y as usize * width + x as usize].0;
            let checker = if (x / 10 + y / 10).is_multiple_of(2) {
                234
            } else {
                197
            };
            let bg = u16::from(matte.unwrap_or(checker));
            let a = u16::from(alpha);
            let mix = |v: u8| ((u16::from(v) * a + bg * (255 - a) + 127) / 255) as u8;
            Rgba([mix(r), mix(g), mix(b), 255])
        });
        let png = thumbnail(&picture)?;
        self.reviewed += 1;
        Ok(
            json!({"source":path,"summary":source.summary,"details":source.details,
            "target":source.target(&self.plan.settings),"png":png}),
        )
    }
}

// The JSON pipe is serialized. Keep it free to stop an in-flight codec before publication.
struct Job {
    progress: Arc<Progress>,
    worker: JoinHandle<(Review, Result<Value>)>,
}

#[derive(Default)]
pub struct Queue {
    ticket: u64,
    pending: Option<Review>,
    job: Option<Job>,
}

impl Drop for Queue {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.progress.cancel();
            let _ = job.worker.join();
        }
    }
}

impl Queue {
    fn poll(&mut self, cancel: bool) -> Result<Value> {
        let job = self.job.as_ref().context("No conversion in progress.")?;
        if cancel {
            job.progress.cancel();
        }
        if !job.worker.is_finished() {
            return Ok(json!({"working":true, "percent":job.progress.percent()}));
        }
        let job = self.job.take().unwrap();
        let (review, result) = job
            .worker
            .join()
            .map_err(|_| anyhow::anyhow!("Image processing stopped unexpectedly."))?;
        if job.progress.canceled() {
            // A stop may arrive just after publication. Report that completed copy.
            return Ok(result.unwrap_or_else(|_| json!({"canceled":true})));
        }
        let result = result?;
        if review.written < review.inputs.len() {
            self.pending = Some(review);
        }
        Ok(result)
    }

    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        requested(request)?;
        if op == "image.plan" {
            ensure!(self.job.is_none(), "Finish or stop the active image first.");
            self.pending = None;
            let plan = plan(request)?;
            let inputs = files::paths(request, 128, false)?
                .into_iter()
                .map(|path| check_file(&path).map(|stamp| (path, stamp)))
                .collect::<Result<_>>()?;
            self.ticket += 1;
            self.pending = Some(Review {
                inputs,
                plan,
                reviewed: 0,
                written: 0,
            });
            return Ok(json!(self.ticket));
        }
        ensure!(
            request["ticket"] == self.ticket,
            "The conversion changed. Review again."
        );
        match op {
            "image.previewCopy" | "image.convertCopy" => {
                let write = op == "image.convertCopy";
                if write {
                    confirmed(request)?;
                }
                let mut review = self.pending.take().context("Review the images first.")?;
                let progress = Arc::new(Progress::default());
                let signal = Arc::clone(&progress);
                let worker =
                    thread::Builder::new()
                        .name("Image copies".into())
                        .spawn(move || {
                            let result = review.next(write, &signal);
                            (review, result)
                        })?;
                self.job = Some(Job { progress, worker });
                self.poll(false)
            }
            "image.copyStatus" => self.poll(false),
            "image.cancelCopies" if self.job.is_some() => self.poll(true),
            "image.cancelCopies" => {
                self.pending = None;
                Ok(json!({"canceled":true}))
            }
            _ => bail!("Unknown conversion command."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    fn request(paths: &[&Path]) -> Value {
        json!({"requested": true, "paths": paths, "format": "TIFF", "size": "Fit box",
                "width": 12, "height": 9, "quality": 88, "matte": "Keep alpha"})
    }

    fn run(queue: &mut Queue, op: &str, command: &Value) -> Result<Value> {
        let mut result = queue.handle(op, command)?;
        while result["working"] == true {
            thread::sleep(Duration::from_millis(1));
            result = queue.handle("image.copyStatus", command)?;
        }
        Ok(result)
    }

    #[test]
    fn batch_needs_full_review_consent_and_a_current_ticket() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let a = dir.path().join("a.gif");
        let b = dir.path().join("b.tif");
        let image = RgbaImage::from_pixel(32, 16, Rgba([20, 230, 40, 255]));
        image.save(&a)?;
        image.save(&b)?;
        let mut queue = Queue::default();
        let plan = request(&[&a, &b]);
        let ticket = queue.handle("image.plan", &plan)?;
        let mut command = json!({"ticket":ticket,"requested":true,"confirmed":true});
        run(&mut queue, "image.previewCopy", &command)?;
        assert!(run(&mut queue, "image.convertCopy", &command).is_err());
        assert_eq!(fs::read_dir(dir.path())?.count(), 2);
        command["ticket"] = queue.handle("image.plan", &plan)?;
        assert!(
            queue
                .handle(
                    "image.previewCopy",
                    &json!({"ticket":ticket,"requested":true})
                )
                .is_err()
        );
        for input in [&a, &b] {
            let preview = run(&mut queue, "image.previewCopy", &command)?;
            assert_eq!(preview["source"], json!(input));
            assert!(!preview["png"].as_str().unwrap().is_empty());
        }
        let unconfirmed = json!({"ticket":command["ticket"],"requested":true});
        assert!(queue.handle("image.convertCopy", &unconfirmed).is_err());
        let occupied = dir.path().join("a - converted.tiff");
        fs::write(&occupied, b"keep")?;
        let original = fs::read(&a)?;
        let saved = run(&mut queue, "image.convertCopy", &command)?;
        assert_eq!(
            image::image_dimensions(saved["path"].as_str().unwrap())?,
            (12, 6)
        );
        assert_eq!(fs::read(occupied)?, b"keep");
        assert_eq!(fs::read(a)?, original);
        queue.handle("image.cancelCopies", &command)?;
        assert!(queue.handle("image.convertCopy", &command).is_err());
        assert_eq!(fs::read_dir(dir.path())?.count(), 4);
        Ok(())
    }

    #[test]
    fn changing_the_source_after_review_does_not_publish_a_copy() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.png");
        RgbaImage::new(16, 8).save(&path)?;
        let mut queue = Queue::default();
        let mut plan = request(&[&path]);
        plan["format"] = json!("JPEG");
        assert!(queue.handle("image.plan", &plan).is_err());
        plan["matte"] = json!("White");
        let ticket = queue.handle("image.plan", &plan)?;
        let command = json!({"ticket":ticket,"requested":true,"confirmed":true});
        run(&mut queue, "image.previewCopy", &command)?;
        fs::write(&path, b"replacement")?;
        let err = run(&mut queue, "image.convertCopy", &command).unwrap_err();
        assert!(err.to_string().contains("changed"));
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        assert_eq!(fs::read(path)?, b"replacement");
        Ok(())
    }
}
