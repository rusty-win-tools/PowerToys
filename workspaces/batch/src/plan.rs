use crate::{
    clock::{self, Clock},
    win::{self, Stamp},
};
use anyhow::{Context, Result, bail, ensure};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, imageops::FilterType,
    metadata::Orientation,
};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};
use time::OffsetDateTime;

const MAX_FILES: usize = 5_000;
pub const MAX_EDGE: u32 = 16_384;
pub const MAX_RULES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Group {
    Extension,
    Kind,
    Month,
    Folder(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Bmp,
    WebP,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Bmp => "bmp",
            Self::WebP => "webp",
        }
    }

    fn from_extension(ext: &str) -> Result<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "png" => Ok(Self::Png),
            "jpg" | "jpeg" => Ok(Self::Jpeg),
            "bmp" => Ok(Self::Bmp),
            "webp" => Ok(Self::WebP),
            _ => bail!("Use PNG, JPEG, WebP or BMP for image rules"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    Affix {
        prefix: String,
        suffix: String,
    },
    Replace {
        find: String,
        with: String,
    },
    Number {
        start: u32,
        digits: usize,
        append: bool,
    },
    Case {
        upper: bool,
    },
    Organize(Group),
    Resize {
        width: u32,
        height: u32,
        fit: bool,
    },
    Convert(Format),
    Clock(Clock),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub enabled: bool,
    pub rule: Rule,
}

impl From<Rule> for Step {
    fn from(rule: Rule) -> Self {
        Self {
            enabled: true,
            rule,
        }
    }
}

type Size = (u32, u32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageEdit {
    pub before: Size,
    sizes: Vec<Size>,
    pub format: Format,
}

fn dimensions((w, h): Size) -> Result<()> {
    ensure!(
        (1..=MAX_EDGE).contains(&w)
            && (1..=MAX_EDGE).contains(&h)
            && u64::from(w) * u64::from(h) <= 40_000_000,
        "Image exceeds 40 MP or {MAX_EDGE} pixels per side"
    );
    Ok(())
}

fn decoder(file: &File) -> Result<impl ImageDecoder + '_> {
    let mut reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_alloc = Some(384 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader
        .into_decoder()
        .context("Cannot read PNG, JPEG, WebP or BMP data")?;
    dimensions(decoder.dimensions())?;
    Ok(decoder)
}

impl ImageEdit {
    fn new(file: &File, format: Format) -> Result<Self> {
        let mut decoder = decoder(file)?;
        let (w, h) = decoder.dimensions();
        let before = match decoder.orientation()? {
            Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH => (h, w),
            _ => (w, h),
        };
        Ok(Self {
            before,
            sizes: vec![],
            format,
        })
    }

    pub fn after(&self) -> Size {
        self.sizes.last().copied().unwrap_or(self.before)
    }

    fn resize(&mut self, width: u32, height: u32, fit: bool) -> Result<()> {
        let (w, h) = self.after();
        let size = if fit {
            let scale = (width as f64 / w as f64)
                .min(height as f64 / h as f64)
                .min(1.);
            (
                (w as f64 * scale).round().max(1.) as u32,
                (h as f64 * scale).round().max(1.) as u32,
            )
        } else {
            (width, height)
        };
        dimensions(size)?;
        // Lanczos resampling first allocates a vertical pass at the old width.
        ensure!(
            u64::from(w) * u64::from(size.1) <= 40_000_000,
            "Resize intermediate exceeds 40 MP. Reduce width before increasing height."
        );
        if size != (w, h) {
            self.sizes.push(size);
        }
        Ok(())
    }

    pub fn render(&self, source: &File, target: &mut File) -> Result<()> {
        let mut decoder = decoder(source)?;
        let orientation = decoder.orientation()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        ensure!(
            (image.width(), image.height()) == self.before,
            "Image changed since preview"
        );
        for &(w, h) in &self.sizes {
            image = image.resize_exact(w, h, FilterType::Lanczos3);
        }
        let mut writer = BufWriter::new(target);
        match self.format {
            Format::Jpeg => image.write_with_encoder(
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 92),
            )?,
            Format::Png => image.write_to(&mut writer, ImageFormat::Png)?,
            Format::WebP => image.write_to(&mut writer, ImageFormat::WebP)?,
            Format::Bmp => image.write_to(&mut writer, ImageFormat::Bmp)?,
        }
        writer.flush()?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub source: PathBuf,
    pub target: PathBuf,
    pub stamp: Option<Stamp>,
    pub image: Option<ImageEdit>,
    pub clock: Option<clock::Edit>,
    pub skipped: Option<String>,
    pub issue: Option<String>,
}

impl Row {
    pub fn changed(&self) -> bool {
        self.issue.is_none() && self.skipped.is_none() && self.source != self.target
    }

    pub fn is_copy(&self) -> bool {
        self.image.is_some() || self.clock.is_some()
    }

    pub fn name(&self) -> String {
        self.source
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    pub fn relative(&self) -> String {
        self.target
            .strip_prefix(self.source.parent().unwrap_or(Path::new("")))
            .unwrap_or(&self.target)
            .to_string_lossy()
            .into_owned()
    }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_uppercase()
}

pub fn add_paths(mut files: Vec<PathBuf>, inputs: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    let mut seen: HashSet<_> = files.iter().map(|p| key(p)).collect();
    for input in inputs {
        let path = std::path::absolute(&input)?;
        win::check_path(&path)?;
        let mut added = vec![];
        if path.is_dir() {
            let _locks = win::directories(&path, false)?;
            for entry in fs::read_dir(&path)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    added.push(entry.path());
                    ensure!(added.len() <= MAX_FILES, "Choose at most {MAX_FILES} files");
                }
            }
            added.sort_by_cached_key(|p| key(p));
        } else {
            added.push(path);
        }
        files.extend(added.into_iter().filter(|p| seen.insert(key(p))));
        ensure!(files.len() <= MAX_FILES, "Choose at most {MAX_FILES} files");
    }
    Ok(files)
}

fn kind(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "svg" | "bmp" | "webp" | "tiff" | "heic" => "Images",
        "mp4" | "mkv" | "mov" | "avi" | "webm" => "Video",
        "mp3" | "aac" | "wav" | "flac" | "ogg" | "m4a" => "Audio",
        "zip" | "rar" | "7z" | "tar" | "gz" => "Archives",
        "txt" | "md" | "pdf" | "doc" | "docx" | "xlsx" | "csv" | "pptx" | "rtf" => "Documents",
        _ => "Other",
    }
}

fn check_folder(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            win::regular(&meta)?;
            ensure!(meta.is_dir(), "{} is already a file", path.display());
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

fn prepare(row: &mut Row, steps: &[Step], index: usize) -> Result<()> {
    let path = &row.source;
    win::check_path(path)?;
    let mut parent = path.parent().context("Choose a file")?.to_owned();
    let _locks = win::directories(&parent, false)?;
    let file = win::open(path, false)?;
    row.stamp = Some(win::stamp(&file)?);
    let mut stem = path
        .file_stem()
        .context("Missing name")?
        .to_string_lossy()
        .into_owned();
    let mut ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut clocks = steps.iter().filter_map(|s| match &s.rule {
        Rule::Clock(clock) if s.enabled => Some(clock),
        _ => None,
    });
    if let Some(clock) = clocks.next() {
        ensure!(clocks.next().is_none(), "Use only one camera clock rule");
        ensure!(
            !steps
                .iter()
                .any(|s| s.enabled && matches!(s.rule, Rule::Resize { .. } | Rule::Convert(_))),
            "Camera clock copies cannot be resized or transcoded. Disable Resize and Convert."
        );
        // An unsupported photo must not accidentally fall back to a rename.
        if !matches!(ext.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "jpe") {
            row.skipped = Some("Not a .jpg, .jpeg or .jpe file".into());
            return Ok(());
        }
        let offset = clock.offset();
        match clock::Edit::read(&file, offset.as_ref().copied().unwrap_or(0)) {
            Ok(edit) => row.clock = Some(edit),
            Err(e) => {
                row.skipped = Some(format!("{e:#}"));
                return Ok(());
            }
        }
        if offset? == 0 {
            row.skipped = Some("Set a non-zero camera correction".into());
            return Ok(());
        }
    }
    for step in steps.iter().filter(|s| s.enabled) {
        match &step.rule {
            Rule::Clock(_) => {}
            Rule::Affix { prefix, suffix } => stem = format!("{prefix}{stem}{suffix}"),
            Rule::Replace { find, with } => {
                ensure!(!find.is_empty(), "Enter text to find");
                stem = stem.replace(find, with);
            }
            Rule::Number {
                start,
                digits,
                append,
            } => {
                let n = u64::from(*start) + index as u64;
                let number = format!("{n:0digits$}");
                stem = if *append {
                    format!("{stem}-{number}")
                } else {
                    number
                };
            }
            Rule::Case { upper } => {
                stem = if *upper {
                    stem.to_uppercase()
                } else {
                    stem.to_lowercase()
                }
            }
            Rule::Organize(group) => {
                let folder = match group {
                    Group::Extension if ext.is_empty() => "No extension".into(),
                    Group::Extension => ext.to_lowercase(),
                    Group::Kind => kind(&ext).into(),
                    Group::Month => {
                        let stamp = OffsetDateTime::from(file.metadata()?.modified()?);
                        format!("{:04}-{:02}", stamp.year(), u8::from(stamp.month()))
                    }
                    Group::Folder(folder) => folder.clone(),
                };
                win::check_name(&folder)?;
                parent.push(folder);
                win::check_path(&parent)?;
                check_folder(&parent)?;
            }
            Rule::Resize { width, height, fit } => {
                if row.image.is_none() {
                    row.image = Some(ImageEdit::new(&file, Format::from_extension(&ext)?)?);
                }
                row.image.as_mut().unwrap().resize(*width, *height, *fit)?;
            }
            Rule::Convert(format) => {
                if let Some(edit) = &mut row.image {
                    edit.format = *format;
                } else {
                    row.image = Some(ImageEdit::new(&file, *format)?);
                }
                ext = format.extension().to_owned();
            }
        }
        ensure!(
            stem.encode_utf16().count() <= 255,
            "Name exceeds 255 characters"
        );
    }
    ensure!(!stem.is_empty(), "A rule removed the entire name");
    let suffix = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    let name = format!("{stem}{suffix}");
    win::check_name(&name)?;
    row.target = parent.join(name);
    if row.is_copy() && key(&row.target) == key(path) {
        let label = if row.clock.is_some() {
            "corrected"
        } else {
            "copy"
        };
        row.target = parent.join(format!("{stem} - {label}{suffix}"));
    }
    win::check_path(&row.target)
}

pub fn preview(files: &[PathBuf], steps: &[Step]) -> Vec<Row> {
    let mut targets = HashMap::new();
    let inputs: HashSet<_> = files.iter().map(|p| key(p)).collect();
    let mut dirs = HashSet::new();
    let mut rows = Vec::with_capacity(files.len());
    for (index, source) in files.iter().enumerate() {
        let mut row = Row {
            source: source.clone(),
            target: source.clone(),
            stamp: None,
            image: None,
            clock: None,
            skipped: None,
            issue: None,
        };
        if let Err(e) = prepare(&mut row, steps, index) {
            row.issue = Some(format!("{e:#}"));
        } else {
            *targets.entry(key(&row.target)).or_insert(0) += 1;
            dirs.extend(row.target.ancestors().skip(1).map(key));
        }
        rows.push(row);
    }
    for row in &mut rows {
        if row.issue.is_some() {
            continue;
        }
        let target = key(&row.target);
        row.issue = if targets[&target] > 1 {
            Some("Duplicate destination".into())
        } else if dirs.contains(&target) {
            Some("A folder is also needed here".into())
        } else if target != key(&row.source) && inputs.contains(&target) {
            Some("Destination is another input. Chains and cycles are blocked.".into())
        } else if row.source == row.target {
            None
        } else {
            match fs::symlink_metadata(&row.target) {
                Ok(_)
                    if target == key(&row.source)
                        && win::open(&row.target, false)
                            .and_then(|f| win::stamp(&f))
                            .ok()
                            == row.stamp =>
                {
                    None
                }
                Ok(_) => Some("Destination already exists".into()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => Some(format!("Cannot check destination: {e}")),
            }
        };
    }
    rows
}
