use crate::pixels::{self, Mark};
use ab_glyph::{Font, FontRef, OutlinedGlyph, ScaleFont, point};
use anyhow::{Result, ensure};
use image::{Pixel, Rgba, RgbaImage, imageops};
use pulse_ui::egui::{ColorImage, Pos2, Rect, pos2};
use std::{collections::VecDeque, mem, sync::OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Area {
    pub fn clipped(rect: Rect, (width, height): (u32, u32)) -> Option<Self> {
        if !rect.is_positive() {
            return None;
        }
        let x = rect.left().floor() as u32;
        let y = rect.top().floor() as u32;
        let right = (rect.right().ceil() as u32).min(width);
        let bottom = (rect.bottom().ceil() as u32).min(height);
        (x < right && y < bottom).then(|| Self {
            x,
            y,
            w: right - x,
            h: bottom - y,
        })
    }

    pub fn origin(self) -> Pos2 {
        pos2(self.x as f32, self.y as f32)
    }

    pub fn capture(self, source: &RgbaImage) -> RgbaImage {
        imageops::crop_imm(source, self.x, self.y, self.w, self.h).to_image()
    }
}

#[derive(Clone)]
pub enum Annotation {
    Ink(Mark),
    Label {
        at: Pos2,
        height: f32,
        rgb: [u8; 3],
        text: String,
    },
}

fn outline(text: &str, height: f32, at: Pos2) -> Vec<OutlinedGlyph> {
    static FONT: OnceLock<FontRef<'static>> = OnceLock::new();
    let font = FONT.get_or_init(|| {
        FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).expect("embedded UI font")
    });
    let scaled = font.as_scaled(height);
    let mut prev = None;
    let mut pen = point(at.x.round(), at.y.round() + scaled.ascent());
    let mut glyphs = Vec::new();
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(last) = prev {
            pen.x += scaled.kern(last, id);
        }
        if let Some(glyph) = font.outline_glyph(id.with_scale_and_position(height, pen)) {
            glyphs.push(glyph);
        }
        prev = Some(id);
        pen.x += scaled.h_advance(id);
    }
    glyphs
}

fn paint_glyphs(image: &mut RgbaImage, glyphs: Vec<OutlinedGlyph>, rgb: [u8; 3], offset: Pos2) {
    let [r, g, b] = rgb;
    for glyph in glyphs {
        let p = glyph.px_bounds().min;
        glyph.draw(|x, y, coverage| {
            let x = x as i32 + p.x as i32 - offset.x as i32;
            let y = y as i32 + p.y as i32 - offset.y as i32;
            if let Some(pixel) = image.get_pixel_mut_checked(x as u32, y as u32) {
                pixel.blend(&Rgba([r, g, b, (coverage * 255.).round() as u8]));
            }
        });
    }
}

pub fn title(image: &mut RgbaImage, area: Area, text: &str) {
    let mut height = area.h as f32 * 0.62;
    while height >= 1. {
        let glyphs = outline(text, height, Pos2::ZERO);
        let mut bounds = Rect::NOTHING;
        for glyph in &glyphs {
            let rect = glyph.px_bounds();
            bounds.extend_with(pos2(rect.min.x, rect.min.y));
            bounds.extend_with(pos2(rect.max.x, rect.max.y));
        }
        if !bounds.is_positive() {
            return;
        }
        if bounds.width() <= area.w as f32 && bounds.height() <= area.h as f32 {
            let offset = pos2(
                bounds.left() - area.x as f32,
                (bounds.center().y - (area.y as f32 + area.h as f32 / 2.)).round(),
            );
            paint_glyphs(image, glyphs, [255; 3], offset);
            return;
        }
        height *= 0.9;
    }
}

impl Annotation {
    // Live previews and permanent edits both rasterize over a copy of the same source pixels.
    fn patch(&self, image: &RgbaImage) -> Option<Change> {
        let (area, mut pixels);
        match self {
            Self::Ink(mark) => {
                area = Area::clipped(mark.bounds(), image.dimensions())?;
                pixels = area.capture(image);
                mark.render(&mut pixels, area.origin());
            }
            Self::Label {
                at,
                height,
                rgb,
                text,
            } => {
                let glyphs = outline(text, *height, *at);
                let mut rect = Rect::NOTHING;
                for glyph in &glyphs {
                    let b = glyph.px_bounds();
                    rect.extend_with(pos2(b.min.x, b.min.y));
                    rect.extend_with(pos2(b.max.x, b.max.y));
                }
                area = Area::clipped(rect, image.dimensions())?;
                pixels = area.capture(image);
                paint_glyphs(&mut pixels, glyphs, *rgb, area.origin());
            }
        }
        Some(Change::Patch(area, pixels))
    }
}

pub enum Transform {
    Left,
    Right,
    Crop(Area),
    Resize(u32, u32),
}

impl Transform {
    fn apply(self, image: &RgbaImage, limit: u32) -> Result<RgbaImage> {
        Ok(match self {
            Self::Left => imageops::rotate270(image),
            Self::Right => imageops::rotate90(image),
            Self::Crop(area) => {
                ensure!(
                    area.w > 0
                        && area.h > 0
                        && area.x.saturating_add(area.w) <= image.width()
                        && area.y.saturating_add(area.h) <= image.height(),
                    "Select an area inside the image."
                );
                area.capture(image)
            }
            Self::Resize(w, h) => {
                pixels::check_size((w, h), limit)?;
                resize(image, w, h)
            }
        })
    }
}

pub fn resize(image: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    if image.dimensions() == (w, h) {
        return image.clone();
    }
    // Filter premultiplied channels so invisible colors cannot bleed into a transparent edge.
    let mut src = image.clone();
    for pixel in src.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let filter = imageops::FilterType::Triangle;
    // The separable filter's intermediate is source-width × target-height.
    if src.width() * h > 24_000_000 {
        src = imageops::resize(&src, w, src.height(), filter);
    }
    let mut output = imageops::resize(&src, w, h, filter);
    for pixel in output.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = (u32::from(*channel) * 255 + alpha / 2)
                .checked_div(alpha)
                .unwrap_or(0)
                .min(255) as u8;
        }
    }
    output
}

pub struct Update {
    pub area: Option<Area>,
    pub image: ColorImage,
}

enum Change {
    Whole(RgbaImage),
    Patch(Area, RgbaImage),
}

impl Change {
    fn bytes(&self) -> usize {
        match self {
            Self::Whole(image) | Self::Patch(_, image) => image.as_raw().len(),
        }
    }

    fn update(&self) -> Update {
        let (area, image) = match self {
            Self::Whole(image) => (None, image),
            Self::Patch(area, image) => (Some(*area), image),
        };
        Update {
            area,
            image: pixels::texture(image),
        }
    }

    // After the swap the same record is the exact inverse, including transparent RGB bytes.
    fn swap(&mut self, image: &mut RgbaImage) {
        match self {
            Self::Whole(other) => mem::swap(image, other),
            Self::Patch(area, pixels) => {
                let stride = image.width() as usize * 4;
                let len = area.w as usize * 4;
                for (i, row) in pixels.as_mut().chunks_exact_mut(len).enumerate() {
                    let begin = (i + area.y as usize) * stride + area.x as usize * 4;
                    image.as_mut()[begin..begin + len].swap_with_slice(row);
                }
            }
        }
    }
}

struct Step {
    change: Change,
    revision: u64,
}

pub struct Document {
    pub image: RgbaImage,
    pub name: String,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    revision: u64,
    next: u64,
    saved: Option<u64>,
}

#[derive(Default)]
pub struct Status {
    pub name: String,
    pub dirty: bool,
    pub undo: bool,
    pub redo: bool,
}

impl Document {
    pub fn new(image: RgbaImage, name: String, saved: bool) -> Self {
        Self {
            image,
            name,
            undo: VecDeque::new(),
            redo: Vec::new(),
            revision: 0,
            next: 1,
            saved: saved.then_some(0),
        }
    }

    pub fn status(&self) -> Status {
        Status {
            name: self.name.clone(),
            dirty: self.saved != Some(self.revision),
            undo: !self.undo.is_empty(),
            redo: !self.redo.is_empty(),
        }
    }

    pub fn saved(&mut self, name: String) {
        self.saved = Some(self.revision);
        self.name = name;
    }

    pub fn restore(&self, area: Area) -> Update {
        Update {
            area: Some(area),
            image: pixels::texture(&area.capture(&self.image)),
        }
    }

    pub fn preview(&self, annotation: &Annotation) -> Option<Update> {
        annotation.patch(&self.image).map(|patch| patch.update())
    }

    pub fn paint(&mut self, annotation: &Annotation) -> Option<Update> {
        let patch = annotation.patch(&self.image)?;
        Some(self.commit(patch))
    }

    pub fn transform(&mut self, t: Transform, limit: u32) -> Result<Update> {
        let next = t.apply(&self.image, limit)?;
        Ok(self.commit(Change::Whole(next)))
    }

    fn commit(&mut self, change: Change) -> Update {
        self.redo.clear();
        let mut step = Step {
            change,
            revision: self.next,
        };
        self.next += 1;
        let update = self.swap(&mut step);
        self.undo.push_back(step);
        while self.undo.len() > 128
            || self.undo.iter().map(|s| s.change.bytes()).sum::<usize>() > 256 << 20
        {
            self.undo.pop_front();
        }
        update
    }

    fn swap(&mut self, step: &mut Step) -> Update {
        let update = step.change.update();
        step.change.swap(&mut self.image);
        mem::swap(&mut self.revision, &mut step.revision);
        update
    }

    pub fn undo(&mut self) -> Option<Update> {
        let mut step = self.undo.pop_back()?;
        let update = self.swap(&mut step);
        self.redo.push(step);
        Some(update)
    }

    pub fn redo(&mut self) -> Option<Update> {
        let mut step = self.redo.pop()?;
        let update = self.swap(&mut step);
        self.undo.push_back(step);
        Some(update)
    }
}
