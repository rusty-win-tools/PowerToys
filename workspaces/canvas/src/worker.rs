use crate::{
    document::{Annotation, Area, Document, Status, Transform, Update},
    pixels, studio,
};
use anyhow::{Context as _, Result, bail, ensure};
use image::{ExtendedColorType, Rgba, RgbaImage, codecs::jpeg::JpegEncoder};
use pulse_ui::egui::Context;
use rfd::FileDialog;
use std::{
    fs::File,
    io::{BufReader, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread,
    time::Instant,
};

pub enum Source {
    Choose(FileDialog),
    File(PathBuf),
    Clipboard,
    Blank,
}

pub enum Job {
    Load(Source),
    Preview(Option<Annotation>),
    Paint(Annotation),
    Transform(Transform),
    Undo,
    Redo,
    Copy,
    Save(FileDialog),
    Replace(PathBuf),
    Product(Box<studio::Task>),
}

impl Job {
    fn progress(&self) -> Option<&'static str> {
        Some(match self {
            Self::Preview(_) => return None,
            Self::Load(_) => "Opening image…",
            Self::Paint(_) => "Applying annotation…",
            Self::Transform(_) => "Transforming image…",
            Self::Undo | Self::Redo => "Updating image…",
            Self::Copy => "Copying image…",
            Self::Save(_) | Self::Replace(_) => "Saving image…",
            Self::Product(task) => return task.progress(),
        })
    }
}

#[derive(Default)]
pub struct Reply {
    pub status: Status,
    pub updates: Vec<Update>,
    pub notice: Option<String>,
    pub confirm: Option<PathBuf>,
    pub error: Option<String>,
    pub product: Option<studio::Event>,
}

pub struct Worker {
    send: Sender<(Job, u32)>,
    receive: Receiver<Reply>,
    pending: Option<(Job, u32)>,
    running: bool,
    pub progress: Option<(&'static str, Instant)>,
}

impl Worker {
    pub fn start(ctx: Context) -> Self {
        let (send, jobs) = mpsc::channel();
        let (report, receive) = mpsc::channel();
        thread::spawn(move || {
            let mut editor = Editor::default();
            while let Ok((job, limit)) = jobs.recv() {
                let reply = editor.handle(job, limit);
                if report.send(reply).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            send,
            receive,
            pending: None,
            running: false,
            progress: None,
        }
    }

    // Keep one outstanding frame and the newest drag position. A commit supersedes a preview.
    pub fn submit(&mut self, job: Job, limit: u32) {
        if self.progress.is_some() {
            return;
        }
        self.progress = job.progress().map(|label| (label, Instant::now()));
        if self.running {
            self.pending = Some((job, limit));
        } else {
            self.running = true;
            let _ = self.send.send((job, limit));
        }
    }

    pub fn idle(&self) -> bool {
        !self.running
    }

    pub fn poll(&mut self) -> Option<Reply> {
        if !self.running {
            return None;
        }
        match self.receive.try_recv() {
            Ok(reply) => {
                if let Some(next) = self.pending.take() {
                    let _ = self.send.send(next);
                } else {
                    self.progress = None;
                    self.running = false;
                }
                Some(reply)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.running = false;
                self.progress = None;
                Some(Reply {
                    error: Some("The image worker stopped. Restart Canvas.".into()),
                    ..Reply::default()
                })
            }
        }
    }
}

#[derive(Default)]
struct Editor {
    doc: Option<Document>,
    preview: Option<Area>,
}

impl Editor {
    fn handle(&mut self, job: Job, limit: u32) -> Reply {
        let mut reply = Reply::default();
        if let Some(doc) = &self.doc
            && let Some(area) = self.preview.take()
        {
            reply.updates.push(doc.restore(area));
        }
        if let Err(e) = self.run(job, limit, &mut reply) {
            reply.error = Some(format!("{e:#}"));
        }
        if let Some(doc) = &self.doc {
            reply.status = doc.status();
        }
        reply
    }

    fn run(&mut self, job: Job, limit: u32, reply: &mut Reply) -> Result<()> {
        if let Job::Product(task) = job {
            reply.product = Some(task.run(self.doc.as_ref(), limit)?);
            return Ok(());
        }
        if let Job::Load(source) = job {
            if let Some(doc) = open(source, limit)? {
                reply.updates.push(Update {
                    area: None,
                    image: pixels::texture(&doc.image),
                });
                self.doc = Some(doc);
            }
            return Ok(());
        }
        let doc = self.doc.as_mut().context("Open an image first.")?;
        let update = match job {
            Job::Load(_) | Job::Product(_) => unreachable!(),
            Job::Preview(annotation) => {
                let update = annotation.and_then(|a| doc.preview(&a));
                self.preview = update.as_ref().and_then(|u| u.area);
                update
            }
            Job::Paint(a) => {
                let update = doc.paint(&a);
                if update.is_none() {
                    reply.notice = Some("Place the annotation inside the image.".into());
                }
                update
            }
            Job::Transform(t) => Some(doc.transform(t, limit)?),
            Job::Undo => doc.undo(),
            Job::Redo => doc.redo(),
            Job::Copy => {
                arboard::Clipboard::new()?
                    .set_image(arboard::ImageData {
                        width: doc.image.width() as usize,
                        height: doc.image.height() as usize,
                        bytes: doc.image.as_raw().as_slice().into(),
                    })
                    .context("Cannot copy the image to the clipboard")?;
                reply.notice = Some("Full-resolution image copied.".into());
                None
            }
            Job::Save(dialog) => {
                let Some(path) = dialog.save_file() else {
                    return Ok(());
                };
                file_type(&path)?;
                if path.try_exists()? {
                    reply.confirm = Some(path);
                } else {
                    reply.notice = Some(save(doc, &path, false)?);
                }
                None
            }
            Job::Replace(path) => {
                reply.notice = Some(save(doc, &path, true)?);
                None
            }
        };
        reply.updates.extend(update);
        Ok(())
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn open(source: Source, limit: u32) -> Result<Option<Document>> {
    let path = match source {
        Source::Clipboard => {
            let data = arboard::Clipboard::new()?
                .get_image()
                .context("No usable image on the clipboard. Copy a screenshot or bitmap first")?;
            let size = (data.width.try_into()?, data.height.try_into()?);
            pixels::check_size(size, limit)?;
            ensure!(
                data.bytes.len() == data.width * data.height * 4,
                "Invalid clipboard bitmap"
            );
            let image = RgbaImage::from_raw(size.0, size.1, data.bytes.into_owned())
                .context("Invalid clipboard bitmap")?;
            return Ok(Some(Document::new(image, "Clipboard".into(), false)));
        }
        Source::Blank => {
            pixels::check_size((1280, 720), limit)?;
            let image = RgbaImage::from_pixel(1280, 720, Rgba([255; 4]));
            return Ok(Some(Document::new(image, "Untitled".into(), true)));
        }
        Source::File(path) => path,
        Source::Choose(dialog) => {
            let Some(path) = dialog.pick_file() else {
                return Ok(None);
            };
            path
        }
    };
    let file = File::open(&path).with_context(|| format!("Cannot open {}", name(&path)))?;
    let image = pixels::decode(BufReader::new(file), limit)?;
    Ok(Some(Document::new(image, name(&path), true)))
}

#[derive(Clone, Copy)]
pub enum FileType {
    Png,
    Jpeg,
}

fn file_type(path: &Path) -> Result<FileType> {
    match path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => Ok(FileType::Png),
        "jpg" | "jpeg" => Ok(FileType::Jpeg),
        _ => bail!("Name the file with a .png, .jpg or .jpeg extension."),
    }
}

pub fn encode(out: impl Write, image: &RgbaImage, format: FileType) -> Result<()> {
    match format {
        FileType::Png => pixels::png(out, image)?,
        FileType::Jpeg => {
            let mut rgb = Vec::with_capacity((image.width() * image.height() * 3) as usize);
            for pixel in image.pixels() {
                let alpha = u32::from(pixel[3]);
                for &channel in &pixel.0[..3] {
                    rgb.push((255 - ((255 - u32::from(channel)) * alpha + 127) / 255) as u8);
                }
            }
            JpegEncoder::new_with_quality(out, 94).encode(
                &rgb,
                image.width(),
                image.height(),
                ExtendedColorType::Rgb8,
            )?;
        }
    }
    Ok(())
}

fn save(doc: &mut Document, path: &Path, replace: bool) -> Result<String> {
    let format = file_type(path)?;
    pixels::save(path, replace, |out| encode(out, &doc.image, format))
        .with_context(|| format!("Cannot save {}", name(path)))?;
    doc.saved(name(path));
    Ok(format!("Saved {}", path.display()))
}
