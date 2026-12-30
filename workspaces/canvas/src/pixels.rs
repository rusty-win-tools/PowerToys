use anyhow::{Context, Result, ensure};
use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageReader, Limits, Pixel, Rgba, RgbaImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use pulse_ui::egui::{ColorImage, Pos2, Rect, pos2, vec2};
use std::{
    io::{BufRead, BufWriter, Seek, Write},
    path::Path,
};

pub const MAX_SIDE: u32 = 8192;

pub fn check_size((w, h): (u32, u32), limit: u32) -> Result<()> {
    let side = limit.min(MAX_SIDE);
    ensure!(
        (1..=side).contains(&w) && (1..=side).contains(&h) && w * h <= 24_000_000,
        "Image size {w} × {h} is not supported. Use up to {side} px per side and 24 megapixels."
    );
    Ok(())
}

pub fn decode(reader: impl BufRead + Seek, limit: u32) -> Result<RgbaImage> {
    let mut src = ImageReader::new(reader).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(limit.min(MAX_SIDE));
    limits.max_image_height = limits.max_image_width;
    limits.max_alloc = Some(256 << 20);
    src.limits(limits);
    let mut decoder = src.into_decoder().context("Cannot read this image")?;
    check_size(decoder.dimensions(), limit)?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image.into_rgba8())
}

pub fn texture(image: &RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

pub fn png(out: impl Write, image: &RgbaImage) -> Result<()> {
    PngEncoder::new_with_quality(out, CompressionType::Fast, FilterType::Adaptive).write_image(
        image,
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(())
}

/// Only publish complete, flushed files. A new destination must stay new until publication.
pub fn save(
    path: &Path,
    replace: bool,
    write: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("No output folder")?)?;
    {
        let mut out = BufWriter::new(file.as_file_mut());
        write(&mut out)?;
        out.flush()?;
    }
    file.as_file().sync_all()?;
    if replace {
        file.persist(path)?;
    } else {
        file.persist_noclobber(path)?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Pen,
    Arrow,
    Box,
}

#[derive(Clone, Debug)]
pub struct Mark {
    pub shape: Shape,
    pub width: f32,
    pub rgb: [u8; 3],
    pub points: Vec<[f32; 2]>,
}

impl Mark {
    pub fn new(shape: Shape, width: f32, rgb: [u8; 3], start: Pos2) -> Self {
        Self {
            shape,
            width,
            rgb,
            points: vec![start.into()],
        }
    }

    pub fn extend(&mut self, to: Pos2) {
        let last = self.points.last().expect("mark has a start");
        if self.shape != Shape::Pen && self.points.len() > 1 {
            self.points[1] = to.into();
        } else if Pos2::from(*last).distance_sq(to) >= 0.04 && self.points.len() < 65_536 {
            self.points.push(to.into());
        }
    }

    pub fn segments(&self, mut segment: impl FnMut(Pos2, Pos2)) {
        let start = Pos2::from(self.points[0]);
        let end = Pos2::from(self.points[self.points.len() - 1]);
        if self.points.len() == 1 {
            return segment(start, start);
        }
        match self.shape {
            Shape::Pen => {
                for pair in self.points.windows(2) {
                    segment(pair[0].into(), pair[1].into());
                }
            }
            Shape::Box => {
                let a = pos2(end.x, start.y);
                let b = pos2(start.x, end.y);
                segment(start, a);
                segment(a, end);
                segment(end, b);
                segment(b, start);
            }
            Shape::Arrow => {
                segment(start, end);
                let v = start - end;
                if v.length_sq() > 0. {
                    let d = v.normalized() * (self.width * 4.).max(10.).min(v.length() * 0.5);
                    let wing = vec2(-d.y, d.x) * 0.55;
                    segment(end, end + d + wing);
                    segment(end, end + d - wing);
                }
            }
        }
    }

    pub fn bounds(&self) -> Rect {
        let mut bounds = Rect::NOTHING;
        self.segments(|a, b| {
            bounds.extend_with(a);
            bounds.extend_with(b);
        });
        bounds.expand(self.width * 0.5 + 1.)
    }

    pub fn render(&self, image: &mut RgbaImage, origin: Pos2) {
        self.segments(|a, b| {
            let from = a - origin.to_vec2();
            let delta = b - a;
            let len_sq = delta.length_sq();
            let reach = (self.width + 1.) * 0.5;
            let top = (from.y + delta.y.min(0.) - reach).floor() as u32;
            let bottom = (from.y + delta.y.max(0.) + reach).ceil() as u32;
            for y in top..bottom.min(image.height()) {
                let dy = y as f32 + 0.5 - from.y;
                // Bound this scanline by the capsule, not the whole diagonal's rectangle.
                let (x1, x2) = if delta.y.abs() > 0.001 {
                    let at =
                        |offset: f32| from.x + delta.x * ((dy + offset) / delta.y).clamp(0., 1.);
                    (at(-reach), at(reach))
                } else {
                    (from.x, from.x + delta.x)
                };
                let left = (x1.min(x2) - reach).floor() as u32;
                let right = (x1.max(x2) + reach).ceil() as u32;
                for x in left..right.min(image.width()) {
                    let offset = vec2(x as f32 + 0.5 - from.x, dy);
                    let t = if len_sq > 0. {
                        (offset.dot(delta) / len_sq).clamp(0., 1.)
                    } else {
                        0.
                    };
                    let coverage = reach - (offset - t * delta).length();
                    if coverage > 0. {
                        let [r, g, b] = self.rgb;
                        let alpha = (coverage * 255.).round() as u8;
                        image.get_pixel_mut(x, y).blend(&Rgba([r, g, b, alpha]));
                    }
                }
            }
        });
    }
}
