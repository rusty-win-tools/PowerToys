use crate::{
    document::{self, Area},
    pixels,
};
use anyhow::{Context, Result, ensure};
use image::{Rgba, RgbaImage, imageops};
use pulse_ui::egui::{Pos2, Rect, vec2};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

pub const MAX_SHOTS: usize = 100;
pub const MAX_MASKS: usize = 32;
const REDACTION: Rgba<u8> = Rgba([15, 19, 29, 255]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    #[default]
    Wide,
    FullHd,
    Link,
    Square,
    Portrait,
}

impl Size {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Wide => (1600, 900),
            Self::FullHd => (1920, 1080),
            Self::Link => (1200, 630),
            Self::Square => (1080, 1080),
            Self::Portrait => (1080, 1350),
        }
    }

    pub fn label(self) -> String {
        let (w, h) = self.dimensions();
        let name = match self {
            Self::Wide => "Wide",
            Self::FullHd => "Full HD",
            Self::Link => "Link card",
            Self::Square => "Square",
            Self::Portrait => "Portrait",
        };
        format!("{name}  ·  {w} × {h}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Framing {
    Bare,
    Outline,
    Title,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Style {
    pub size: Size,
    pub trim: bool,
    pub tolerance: u8,
    pub padding: u32,
    pub gradient: bool,
    pub background: [u8; 3],
    pub end: [u8; 3],
    pub accent: [u8; 3],
    pub frame: Framing,
    pub brand: String,
    pub shadow: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            size: Size::Wide,
            trim: true,
            tolerance: 4,
            padding: 64,
            gradient: true,
            background: [21, 33, 65],
            end: [81, 72, 166],
            accent: [126, 227, 211],
            frame: Framing::Title,
            brand: String::new(),
            shadow: true,
        }
    }
}

impl Style {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.padding <= 180 && self.tolerance <= 32,
            "Invalid padding or trim tolerance"
        );
        ensure!(
            self.brand.chars().count() <= 32 && !self.brand.contains(char::is_control),
            "Use one line of up to 32 characters for the brand"
        );
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Option<Self>> {
        if !path.try_exists()? {
            return Ok(None);
        }
        let file = File::open(path)?;
        ensure!(file.metadata()?.len() <= 4096, "Invalid saved style");
        let style: Self = serde_json::from_reader(BufReader::new(file))?;
        style.validate()?;
        Ok(Some(style))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        pixels::save(path, true, |out| Ok(serde_json::to_writer(out, self)?))
    }
}

#[derive(Clone)]
pub enum Source {
    File(PathBuf),
    Editor(String, Arc<RgbaImage>),
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Self::Editor(name, _) => format!("Editor · {name}"),
        }
    }

    fn image(&self) -> Result<RgbaImage> {
        match self {
            Self::Editor(_, snapshot) => Ok((**snapshot).clone()),
            Self::File(path) => {
                let file =
                    File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
                ensure!(
                    file.metadata()?.is_file(),
                    "Choose an image file, not a folder"
                );
                pixels::decode(BufReader::new(file), pixels::MAX_SIDE)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proof {
    pub original: blake3::Hash,
    output: blake3::Hash,
}

fn fingerprint(image: &RgbaImage) -> blake3::Hash {
    blake3::Hasher::new()
        .update(&image.width().to_le_bytes())
        .update(&image.height().to_le_bytes())
        .update(image.as_raw())
        .finalize()
}

#[derive(Clone)]
pub struct Shot {
    pub source: Source,
    pub masks: Vec<Area>,
    pub original: Option<blake3::Hash>,
    pub approval: Option<Proof>,
}

impl Shot {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            masks: Vec::new(),
            original: None,
            approval: None,
        }
    }
}

fn whole(image: &RgbaImage) -> Area {
    Area {
        x: 0,
        y: 0,
        w: image.width(),
        h: image.height(),
    }
}

pub fn trim(image: &RgbaImage, tolerance: u8) -> Area {
    let all = whole(image);
    let corner = image[(0, 0)];
    let background = |pixel: &Rgba<u8>| {
        (corner[3] == 0 && pixel[3] == 0)
            || (0..4).all(|i| pixel[i].abs_diff(corner[i]) <= tolerance)
    };
    if ![
        image[(all.w - 1, 0)],
        image[(0, all.h - 1)],
        image[(all.w - 1, all.h - 1)],
    ]
    .iter()
    .all(background)
    {
        return all;
    }
    let (mut left, mut top, mut right, mut bottom) = (all.w, all.h, 0, 0);
    for (x, y, pixel) in image.enumerate_pixels() {
        if !background(pixel) {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    if left >= right || top >= bottom {
        return all;
    }
    Area {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
}

fn rect(area: Area) -> Rect {
    Rect::from_min_size(area.origin(), vec2(area.w as f32, area.h as f32))
}

#[derive(Clone, Copy)]
pub struct Layout {
    pub source: (u32, u32),
    pub crop: Area,
    pub picture: Area,
    card: Area,
    title: u32,
    edge: u32,
}

impl Layout {
    fn new(source: (u32, u32), crop: Area, style: &Style) -> Self {
        let (w, h) = style.size.dimensions();
        let title = if style.frame == Framing::Title {
            (w.min(h) / 18).clamp(40, 64)
        } else {
            0
        };
        let edge = if style.frame == Framing::Bare { 0 } else { 4 };
        let inset = 2 * (style.padding + edge);
        let scale =
            ((w - inset) as f64 / crop.w as f64).min((h - inset - title) as f64 / crop.h as f64);
        let pw = (crop.w as f64 * scale).round().max(1.) as u32;
        let ph = (crop.h as f64 * scale).round().max(1.) as u32;
        let cw = if title > 0 {
            pw.max((84 + 18 * style.brand.chars().count() as u32).min(w - inset))
        } else {
            pw
        } + 2 * edge;
        let ch = ph + title + 2 * edge;
        let card = Area {
            x: (w - cw) / 2,
            y: (h - ch) / 2,
            w: cw,
            h: ch,
        };
        let picture = Area {
            x: (w - pw) / 2,
            y: card.y + edge + title,
            w: pw,
            h: ph,
        };
        Self {
            source,
            crop,
            picture,
            card,
            title,
            edge,
        }
    }

    pub fn mask(&self, drag: Rect) -> Option<Area> {
        let picture = rect(self.picture);
        let crop = rect(self.crop);
        let clipped = drag.intersect(picture);
        if !clipped.is_positive() {
            return None;
        }
        let source = |p: Pos2| crop.min + (p - picture.min) * (crop.size() / picture.size());
        let bounds = Rect::from_min_max(source(clipped.min), source(clipped.max)).intersect(crop);
        Area::clipped(bounds, self.source)
    }

    pub fn band(&self, bottom: bool) -> Area {
        let h = self.crop.h.div_ceil(10);
        let y = self.crop.y + if bottom { self.crop.h - h } else { 0 };
        Area { y, h, ..self.crop }
    }
}

fn fill(image: &mut RgbaImage, area: Area, color: Rgba<u8>) {
    for y in area.y..area.y + area.h {
        for x in area.x..area.x + area.w {
            image[(x, y)] = color;
        }
    }
}

fn backdrop(style: &Style, layout: Layout) -> RgbaImage {
    let (w, h) = style.size.dimensions();
    let card = layout.card;
    let mut output = RgbaImage::from_fn(w, h, |x, y| {
        let distance = if style.shadow {
            let dx = x.abs_diff(x.clamp(card.x, card.x + card.w));
            let dy = y.abs_diff(y.clamp(card.y + 8, card.y + card.h + 8));
            dx.max(dy).min(24)
        } else {
            24
        };
        let mix = if style.gradient {
            (x + y) * 255 / (w + h - 2)
        } else {
            0
        };
        let mut pixel = [255u8; 4];
        for (i, channel) in pixel[..3].iter_mut().enumerate() {
            let a = u32::from(style.background[i]);
            let b = u32::from(style.end[i]);
            *channel = (((255 - mix) * a + mix * b) * (48 + distance) / (255 * 72)) as u8;
        }
        Rgba(pixel)
    });
    if layout.edge != 0 {
        let [r, g, b] = style.accent;
        let accent = Rgba([r, g, b, 255]);
        fill(&mut output, card, accent);
        let body = Area {
            x: card.x + layout.edge,
            y: card.y + layout.edge,
            w: card.w - 2 * layout.edge,
            h: card.h - 2 * layout.edge,
        };
        fill(&mut output, body, Rgba([24, 28, 40, 255]));
        if layout.title > 0 {
            for (i, height) in [10, 20, 15].into_iter().enumerate() {
                fill(
                    &mut output,
                    Area {
                        x: body.x + 14 + i as u32 * 7,
                        y: body.y + (layout.title - height) / 2,
                        w: 4,
                        h: height,
                    },
                    accent,
                );
            }
            let line = Area {
                x: body.x + 44,
                y: body.y,
                w: body.w - 56,
                h: layout.title,
            };
            document::title(&mut output, line, style.brand.trim());
        }
    }
    output
}

pub struct Render {
    pub image: RgbaImage,
    pub layout: Layout,
    pub proof: Proof,
}

pub fn render(shot: &Shot, style: &Style) -> Result<Render> {
    style.validate()?;
    let mut image = shot.source.image()?;
    let original = fingerprint(&image);
    ensure!(
        shot.original.is_none_or(|expected| expected == original),
        "Source pixels changed. Reload and check the redactions again."
    );
    // Find the crop before painting, then erase source pixels before filtering.
    // A black overlay drawn only after scaling could leave traces around its edges.
    let crop = if style.trim {
        trim(&image, style.tolerance)
    } else {
        whole(&image)
    };
    let layout = Layout::new(image.dimensions(), crop, style);
    ensure!(shot.masks.len() <= MAX_MASKS, "Too many redactions");
    for &area in &shot.masks {
        ensure!(
            area.w > 0
                && area.h > 0
                && area.x.saturating_add(area.w) <= image.width()
                && area.y.saturating_add(area.h) <= image.height(),
            "Redaction outside the source"
        );
        fill(&mut image, area, REDACTION);
    }
    if crop != whole(&image) {
        image = crop.capture(&image);
    }
    let area = layout.picture;
    let picture = document::resize(&image, area.w, area.h);
    let mut output = backdrop(style, layout);
    imageops::overlay(&mut output, &picture, area.x.into(), area.y.into());
    // Alpha blending can round an opaque background down by one at a glyph edge.
    for pixel in output.pixels_mut() {
        pixel[3] = 255;
    }
    let proof = Proof {
        original,
        output: fingerprint(&output),
    };
    Ok(Render {
        image: output,
        layout,
        proof,
    })
}

#[derive(Default)]
pub struct Progress {
    stop: AtomicBool,
    index: AtomicUsize,
}

impl Progress {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn current(&self) -> usize {
        self.index.load(Ordering::Relaxed) + 1
    }
}

pub struct Report {
    pub folder: PathBuf,
    pub done: usize,
    pub errors: Vec<(usize, String)>,
    pub stopped: bool,
}

pub fn output_name(index: usize) -> String {
    format!("Shot-{:03}.png", index + 1)
}

pub fn publish(
    shots: &[Shot],
    style: &Style,
    folder: &Path,
    progress: &Progress,
) -> Result<Report> {
    ensure!(
        (1..=MAX_SHOTS).contains(&shots.len()) && shots.iter().all(|s| s.approval.is_some()),
        "Complete the privacy review for each screenshot"
    );
    ensure!(folder.is_dir(), "Choose an existing destination folder");
    for i in 0..shots.len() {
        let path = folder.join(output_name(i));
        ensure!(
            !path.try_exists()?,
            "{} already exists. Choose a fresh folder.",
            path.display()
        );
    }
    let mut report = Report {
        folder: folder.to_owned(),
        done: 0,
        errors: Vec::new(),
        stopped: false,
    };
    for (i, shot) in shots.iter().enumerate() {
        if progress.stop.load(Ordering::Relaxed) {
            report.stopped = true;
            break;
        }
        progress.index.store(i, Ordering::Relaxed);
        let save = || -> Result<()> {
            let result = render(shot, style)?;
            ensure!(
                Some(result.proof) == shot.approval,
                "Does not match the approved preview. Review again."
            );
            pixels::save(&folder.join(output_name(i)), false, |out| {
                pixels::png(out, &result.image)
            })
        };
        match save() {
            Ok(()) => report.done += 1,
            Err(e) => report
                .errors
                .push((i, format!("{}: {e:#}", shot.source.name()))),
        }
    }
    Ok(report)
}
