use crate::{Export, Plan, Progress, input_size, publish};
use anyhow::{Context, Result, bail, ensure};
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageFormat, ImageReader, Limits, RgbImage,
    RgbaImage,
    codecs::{
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType, PngDecoder, PngEncoder},
    },
    imageops,
    metadata::Orientation,
};
use pulse_ui::{bytes, egui::ColorImage};
use std::{
    fs::File,
    io::{self, BufReader, BufWriter, Seek, SeekFrom, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
use tiff::tags::{ExtraSamples, Tag};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

pub const EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jfif", "webp", "bmp", "tiff", "tif", "gif",
];
pub const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 48_000_000;
const MAX_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Format {
    #[default]
    Png,
    Jpeg,
    WebP,
    Bmp,
    Tiff,
}

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::WebP => "WebP",
            Self::Bmp => "BMP",
            Self::Tiff => "TIFF",
        }
    }

    pub fn supports_alpha(self) -> bool {
        matches!(self, Self::Png | Self::WebP | Self::Tiff)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Size {
    #[default]
    Original,
    Edge,
    Box,
}

impl Size {
    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "Original dimensions",
            Self::Edge => "Limit long edge",
            Self::Box => "Fit within a box",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Settings {
    pub format: Format,
    pub size: Size,
    pub width: u32,
    pub height: u32,
    pub quality: u8,
    pub compress_png: bool,
    pub keep_alpha: bool,
    pub black: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            format: Format::Png,
            size: Size::Original,
            width: 1920,
            height: 1080,
            quality: 88,
            compress_png: false,
            keep_alpha: true,
            black: false,
        }
    }
}

impl Settings {
    pub fn extension(&self) -> &'static str {
        match self.format {
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::WebP => "webp",
            Format::Bmp => "bmp",
            Format::Tiff => "tiff",
        }
    }

    pub fn matte(&self) -> Option<u8> {
        if self.keep_alpha && self.format.supports_alpha() {
            None
        } else {
            Some(if self.black { 0 } else { 255 })
        }
    }

    fn fit(&self, (w, h): (u32, u32)) -> (u32, u32) {
        let (x, y) = match self.size {
            Size::Original => return (w, h),
            Size::Edge => (self.width, self.width),
            Size::Box => (self.width, self.height),
        };
        let scale = (f64::from(x.max(1)) / f64::from(w))
            .min(f64::from(y.max(1)) / f64::from(h))
            .min(1.);
        let side = |n: u32| ((f64::from(n) * scale).round() as u32).max(1);
        (side(w), side(h))
    }
}

pub struct Preview {
    pub pixels: Option<ColorImage>,
    pub summary: String,
    pub details: String,
    dimensions: (u32, u32),
    alpha: bool,
}

impl Preview {
    pub fn target(&self, settings: &Settings) -> String {
        let (w, h) = settings.fit(self.dimensions);
        let alpha = if self.alpha {
            match settings.matte() {
                Some(0) => " · black",
                Some(_) => " · white",
                None => " · alpha",
            }
        } else {
            ""
        };
        format!("{} · {w} × {h} px{alpha}", settings.format.label())
    }
}

struct Photo {
    image: DynamicImage,
    format: ImageFormat,
    size: u64,
    oriented: bool,
}

fn check_bounds((w, h): (u32, u32), decoded: u64) -> Result<()> {
    ensure!(
        (1..=MAX_SIDE).contains(&w)
            && (1..=MAX_SIDE).contains(&h)
            && u64::from(w) * u64::from(h) <= MAX_PIXELS,
        "Image is {w} × {h}. Choose up to 48 megapixels and 16,384 px per side"
    );
    ensure!(
        decoded <= MAX_BYTES,
        "Decoded pixels exceed 256 MiB. Try a smaller source"
    );
    Ok(())
}

fn webp(reader: BufReader<File>, progress: &Progress) -> Result<(DynamicImage, Orientation)> {
    let mut decoder = image_webp::WebPDecoder::new(reader)?;
    decoder.set_memory_limit(16 * 1024 * 1024);
    ensure!(
        !decoder.is_animated(),
        "Animated WebP is not supported. Add a still image"
    );
    let (w, h) = decoder.dimensions();
    let count = decoder
        .output_buffer_size()
        .context("WebP dimensions are too large")?;
    check_bounds((w, h), count as u64)?;
    let orientation = decoder
        .exif_metadata()?
        .and_then(|data| Orientation::from_exif_chunk(&data))
        .unwrap_or(Orientation::NoTransforms);
    progress.at("Decoding", 12)?;
    let mut buf = vec![0; count];
    decoder.read_image(&mut buf)?;
    let image = if decoder.has_alpha() {
        DynamicImage::ImageRgba8(RgbaImage::from_raw(w, h, buf).context("Invalid RGBA data")?)
    } else {
        DynamicImage::ImageRgb8(RgbImage::from_raw(w, h, buf).context("Invalid RGB data")?)
    };
    Ok((image, orientation))
}

fn decode(
    mut reader: BufReader<File>,
    format: ImageFormat,
    progress: &Progress,
) -> Result<(DynamicImage, Orientation)> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_BYTES);
    let mut associated_alpha = false;
    match format {
        ImageFormat::WebP => return webp(reader, progress),
        ImageFormat::Gif => {
            let mut options = gif::DecodeOptions::new();
            options.skip_frame_decoding(true);
            let mut frames = options.read_info(&mut reader)?;
            ensure!(frames.next_frame_info()?.is_some(), "No frames found");
            ensure!(
                frames.next_frame_info()?.is_none(),
                "Animated GIF is not supported. Add a still image"
            );
            reader.rewind()?;
        }
        ImageFormat::Tiff => {
            let mut tiff = tiff::decoder::Decoder::new(&mut reader)?;
            ensure!(
                !tiff.more_images(),
                "Multiple TIFF pages found. Add a single-page TIFF"
            );
            associated_alpha = tiff
                .find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)?
                .is_some_and(|samples| {
                    samples.first() == Some(&ExtraSamples::AssociatedAlpha.to_u16())
                });
            reader.rewind()?;
        }
        ImageFormat::Jpeg | ImageFormat::Bmp | ImageFormat::Png => {}
        _ => bail!("Unsupported file contents. Select a still PNG, JPEG, WebP, BMP, TIFF or GIF"),
    }

    let mut decoder: Box<dyn ImageDecoder> = if format == ImageFormat::Png {
        let decoder = PngDecoder::with_limits(reader, limits)?;
        ensure!(
            !decoder.is_apng()?,
            "Animated PNG is not supported. Add a still image"
        );
        Box::new(decoder)
    } else {
        let mut reader = ImageReader::with_format(reader, format);
        reader.limits(limits);
        Box::new(reader.into_decoder()?)
    };
    check_bounds(decoder.dimensions(), decoder.total_bytes())?;
    let orientation = decoder.orientation()?;
    progress.at("Decoding", 12)?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    if associated_alpha && image.color().has_alpha() {
        let mut pixels = image.into_rgba8();
        scale_alpha(&mut pixels, false, progress)?;
        image = DynamicImage::ImageRgba8(pixels);
    }
    Ok((image, orientation))
}

fn load(path: &Path, progress: &Progress) -> Result<Photo> {
    progress.at("Reading", 2)?;
    let size = input_size(path)?;
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .context("Cannot open the source. Check permissions or close other editors")?;
    ensure!(
        file.metadata()?.len() == size && size <= MAX_BYTES,
        "Choose a stable image up to 256 MiB"
    );
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let format = reader
        .format()
        .context("Not a recognized image. Check the file contents")?;
    let (mut image, orientation) =
        decode(reader.into_inner(), format, progress).context("Cannot decode this still image")?;
    progress.at("Orienting", 38)?;
    image.apply_orientation(orientation);
    Ok(Photo {
        image,
        format,
        size,
        oriented: orientation != Orientation::NoTransforms,
    })
}

pub fn inspect(path: &Path, progress: &Progress) -> Result<Preview> {
    let photo = load(path, progress)?;
    progress.at("Preview", 65)?;
    let (w, h) = photo.image.dimensions();
    let color = photo.image.color();
    let alpha = color.has_alpha();
    let depth = color.bits_per_pixel() / u16::from(color.channel_count());
    let mut thumbnail = if w > 400 || h > 250 {
        let mut image = photo.image;
        if alpha {
            let mut pixels = image.into_rgba8();
            scale_alpha(&mut pixels, true, progress)?;
            image = DynamicImage::ImageRgba8(pixels);
        }
        image.thumbnail(400, 250).into_rgba8()
    } else {
        photo.image.into_rgba8()
    };
    if alpha && (w > 400 || h > 250) {
        scale_alpha(&mut thumbnail, false, progress)?;
    }
    let pixels = ColorImage::from_rgba_unmultiplied(
        [thumbnail.width() as usize, thumbnail.height() as usize],
        thumbnail.as_raw(),
    );
    let mut details = format!(
        "{} · {depth}-bit · {}",
        format!("{:?}", photo.format).to_uppercase(),
        if alpha { "Alpha" } else { "Opaque" }
    );
    if photo.oriented {
        details.push_str(" · EXIF applied");
    }
    Ok(Preview {
        pixels: Some(pixels),
        dimensions: (w, h),
        alpha,
        summary: format!("{w} × {h} px · {}", bytes(photo.size)),
        details,
    })
}

fn flatten(rgba: RgbaImage, background: u8, progress: &Progress) -> Result<RgbImage> {
    let mut rgb = RgbImage::new(rgba.width(), rgba.height());
    for (src, dest) in rgba.rows().zip(rgb.rows_mut()) {
        progress.check()?;
        for (pixel, output) in src.zip(dest) {
            let a = u16::from(pixel[3]);
            for (c, &value) in output.0.iter_mut().zip(&pixel.0) {
                *c = ((u16::from(value) * a + u16::from(background) * (255 - a) + 127) / 255) as u8;
            }
        }
    }
    Ok(rgb)
}

fn scale_alpha(image: &mut RgbaImage, premultiply: bool, progress: &Progress) -> Result<()> {
    for row in image.rows_mut() {
        progress.check()?;
        for pixel in row {
            let alpha = u16::from(pixel[3]);
            if alpha != 255 {
                for value in &mut pixel.0[..3] {
                    let c = u16::from(*value);
                    *value = if alpha == 0 {
                        0
                    } else if premultiply {
                        ((c * alpha + 127) / 255) as u8
                    } else {
                        ((c * 255 + alpha / 2) / alpha).min(255) as u8
                    };
                }
            }
        }
    }
    Ok(())
}

fn prepare(image: DynamicImage, settings: Settings, progress: &Progress) -> Result<DynamicImage> {
    progress.at("Color", 42)?;
    let (w, h) = settings.fit(image.dimensions());
    let mut output = if !image.color().has_alpha() {
        DynamicImage::ImageRgb8(image.into_rgb8())
    } else if let Some(background) = settings.matte() {
        DynamicImage::ImageRgb8(flatten(image.into_rgba8(), background, progress)?)
    } else {
        DynamicImage::ImageRgba8(image.into_rgba8())
    };
    if output.dimensions() != (w, h) {
        progress.at("Resizing", 50)?;
        // Interpolation must not leak the hidden RGB of transparent pixels into visible edges.
        if let Some(rgba) = output.as_mut_rgba8() {
            scale_alpha(rgba, true, progress)?;
        }
        output = output.resize_exact(w, h, imageops::FilterType::Lanczos3);
        if let Some(rgba) = output.as_mut_rgba8() {
            scale_alpha(rgba, false, progress)?;
        }
    }
    Ok(output)
}

struct Sink<'a> {
    file: &'a mut File,
    progress: &'a Progress,
}

impl Write for Sink<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.progress.canceled() {
            return Err(io::Error::other("Canceled"));
        }
        self.file.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for Sink<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }
}

fn encode(
    image: &DynamicImage,
    settings: Settings,
    file: &mut File,
    progress: &Progress,
) -> Result<()> {
    let mut writer = BufWriter::new(Sink { file, progress });
    match settings.format {
        Format::Jpeg => {
            JpegEncoder::new_with_quality(&mut writer, settings.quality.clamp(1, 100))
                .encode_image(image)?;
        }
        Format::Png => {
            let compression = if settings.compress_png {
                CompressionType::Best
            } else {
                CompressionType::Fast
            };
            image.write_with_encoder(PngEncoder::new_with_quality(
                &mut writer,
                compression,
                FilterType::Adaptive,
            ))?;
        }
        Format::WebP => image.write_to(&mut writer, ImageFormat::WebP)?,
        Format::Bmp => image.write_to(&mut writer, ImageFormat::Bmp)?,
        Format::Tiff => {
            let mut encoder = tiff::encoder::TiffEncoder::new(&mut writer)?;
            let mut page = encoder
                .new_image::<tiff::encoder::colortype::RGB8>(image.width(), image.height())?;
            if image.color().has_alpha() {
                page.extra_samples(&[ExtraSamples::UnassociatedAlpha])?;
            }
            page.write_data(image.as_bytes())?;
        }
    }
    writer.flush()?;
    writer.get_ref().file.sync_all()?;
    Ok(())
}

pub fn convert(path: &Path, plan: &Plan, progress: &Progress) -> Result<Export> {
    let photo = load(path, progress)?;
    let settings = plan.settings;
    let flattening = photo.image.color().has_alpha() && settings.matte().is_some();
    let output = prepare(photo.image, settings, progress)?;
    progress.at("Encoding", 70)?;
    let mut staged = plan.stage(path)?;
    encode(&output, settings, staged.as_file_mut(), progress)
        .context("Encoding failed. Check free disk space or try another format")?;
    let (w, h) = output.dimensions();
    let mut details = format!("{} · {w} × {h} px", settings.format.label());
    if settings.format == Format::Jpeg {
        details.push_str(&format!(" · quality {}", settings.quality));
    }
    if flattening {
        details.push_str(if settings.black {
            " · black"
        } else {
            " · white"
        });
    }
    publish(staged.into_temp_path(), path, details, progress)
}

#[cfg(test)]
mod tests;
