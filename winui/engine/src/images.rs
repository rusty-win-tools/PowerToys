use super::{confirmed, field, files, measure, requested};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, Rgba, RgbaImage, imageops,
};
use rusty_powertoys_engine::{extract, mixer, ocr, region, source};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io::Cursor,
    path::Path,
};
use windows_sys::Win32::{
    System::SystemInformation::GetTickCount64, UI::WindowsAndMessaging::GetForegroundWindow,
};

pub const FILE_LIMIT: usize = 64 * 1024 * 1024;
const HISTORY_LIMIT: usize = 128 * 1024 * 1024;
type Point = [u32; 2];

fn format(path: &Path) -> Option<ImageFormat> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "bmp" => Some(ImageFormat::Bmp),
        "webp" => Some(ImageFormat::WebP),
        _ => None,
    }
}

pub fn supported(path: &Path) -> bool {
    format(path).is_some()
}

fn decoder(data: &[u8], path: &Path) -> Result<impl ImageDecoder> {
    let kind = format(path).context("Choose a PNG, JPEG, WebP or BMP.")?;
    ensure!(
        image::guess_format(data)? == kind,
        "The picture's extension and content disagree."
    );
    let mut reader = ImageReader::with_format(Cursor::new(data), kind);
    let mut limits = Limits::default();
    limits.max_image_height = Some(16384);
    limits.max_image_width = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    source::check_size(w, h)?;
    Ok(decoder)
}

pub fn validate(path: &Path) -> Result<()> {
    let bytes = files::read(path, FILE_LIMIT)?;
    let _header = decoder(&bytes, path)?;
    Ok(())
}

fn image_file(request: &Value) -> Result<RgbaImage> {
    let path = files::paths(request, 1, false)?.remove(0);
    let bytes = files::read(&path, FILE_LIMIT)?;
    let mut decoder = decoder(&bytes, &path)?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image.into_rgba8())
}

fn png(image: &RgbaImage) -> Result<Vec<u8>> {
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, ImageFormat::Png)?;
    Ok(output.into_inner())
}

pub fn thumbnail(image: &RgbaImage) -> Result<String> {
    let scale = (1400.0 / f64::from(image.width())).min(1000.0 / f64::from(image.height()));
    let bytes = if scale < 1.0 {
        let size = |n: u32| (f64::from(n) * scale).round().max(1.) as u32;
        png(&imageops::thumbnail(
            image,
            size(image.width()),
            size(image.height()),
        ))?
    } else {
        png(image)?
    };
    Ok(STANDARD.encode(bytes))
}

fn select(request: &Value) -> Result<Option<RgbaImage>> {
    confirmed(request)?;
    requested(request)?;
    let owner = request["owner"].as_i64().context("Window required.")? as isize;
    let at = request["at"].as_u64().context("Capture time required.")?;
    ensure!(
        owner != 0
            && unsafe {
                GetForegroundWindow() as isize == owner && GetTickCount64().abs_diff(at) < 1000
            },
        "Capture canceled. Keep the toolbox in front and try again."
    );
    std::thread::Builder::new()
        .name("Region picker".into())
        .spawn(move || region::select(owner))?
        .join()
        .map_err(|_| anyhow::anyhow!("Region picker stopped unexpectedly."))?
}

fn point(request: &Value, key: &str, image: &RgbaImage) -> Result<Point> {
    let p: Point = serde_json::from_value(request[key].clone())?;
    ensure!(
        p[0] < image.width() && p[1] < image.height(),
        "Choose a point inside the image."
    );
    Ok(p)
}

fn color_at(image: &RgbaImage, [x, y]: Point) -> [u8; 3] {
    let [r, g, b, a] = image.get_pixel(x, y).0;
    [r, g, b].map(|v| 255 - ((255 - u16::from(v)) * u16::from(a) / 255) as u8)
}

fn span(image: &RgbaImage, at: Point, axis: usize, tolerance: u8) -> u32 {
    let color = color_at(image, at);
    let same = |value| {
        let mut p = at;
        p[axis] = value;
        color_at(image, p)
            .iter()
            .zip(color)
            .all(|(a, b)| a.abs_diff(b) <= tolerance)
    };
    let mut lo = at[axis];
    let mut hi = lo + 1;
    let limit = [image.width(), image.height()][axis];
    while lo > 0 && same(lo - 1) {
        lo -= 1;
    }
    while hi < limit && same(hi) {
        hi += 1;
    }
    hi - lo
}

fn inspect(image: &RgbaImage, request: &Value) -> Result<Value> {
    let a = point(request, "a", image)?;
    let b = point(request, "b", image)?;
    let tolerance: u8 = serde_json::from_value(request["tolerance"].clone())?;
    let colors = [a, b].map(|p| mixer::hex(color_at(image, p)));
    let comparison = mixer::compare(&colors[0], &colors[1])?;
    let spans = [a, b].map(|p| [0, 1].map(|axis| span(image, p, axis, tolerance)));
    let gap = [0, 1].map(|i| a[i].abs_diff(b[i]).saturating_sub(1));
    let zoom = |[x, y]: Point| -> Result<String> {
        let left = x.saturating_sub(12);
        let top = y.saturating_sub(12);
        let crop = imageops::crop_imm(
            image,
            left,
            top,
            (image.width() - left).min(25),
            (image.height() - top).min(25),
        );
        let mut pixels = imageops::resize(&*crop, 200, 200, imageops::FilterType::Nearest);
        let scale =
            |offset, length| (((offset as f32 + 0.5) * 200.) / length as f32).floor() as i32;
        let cx = scale(x - left, (image.width() - left).min(25));
        let cy = scale(y - top, (image.height() - top).min(25));
        for d in [-10, -9, -8, -7, -6, -5, 5, 6, 7, 8, 9, 10] {
            for (x, y) in [(cx + d, cy), (cx, cy + d)] {
                if let Some(px) = pixels.get_pixel_mut_checked(x as u32, y as u32) {
                    *px = Rgba([255, 32, 86, 255]);
                }
            }
        }
        thumbnail(&pixels)
    };
    Ok(
        json!({"comparison":comparison,"span":spans,"gap":gap,"zoom":[zoom(a)?,zoom(b)?],
        "measure":measure(a.map(|v|v as i32),b.map(|v|v as i32))}),
    )
}

fn draw_line(image: &mut RgbaImage, a: Point, b: Point, color: Rgba<u8>, width: u32) {
    let steps = a[0].abs_diff(b[0]).max(a[1].abs_diff(b[1])).max(1);
    for i in 0..=steps {
        let loc = |axis: usize| (a[axis] * (steps - i) + b[axis] * i + steps / 2) / steps;
        let (x, y) = (loc(0), loc(1));
        for r in y.saturating_sub(width / 2)..=(y + width / 2).min(image.height() - 1) {
            for c in x.saturating_sub(width / 2)..=(x + width / 2).min(image.width() - 1) {
                image.put_pixel(c, r, color);
            }
        }
    }
}

fn edit(image: &RgbaImage, request: &Value) -> Result<RgbaImage> {
    let mode = field(request, "mode")?;
    match mode {
        "Rotate right" => return Ok(imageops::rotate90(image)),
        "Flip horizontal" => return Ok(imageops::flip_horizontal(image)),
        "Resize" => {
            let [w, h]: Point = serde_json::from_value(request["size"].clone())?;
            source::check_size(w, h)?;
            source::check_size(image.width(), h)?;
            return Ok(imageops::resize(
                image,
                w,
                h,
                imageops::FilterType::Lanczos3,
            ));
        }
        _ => {}
    }
    let a = point(request, "a", image)?;
    let b = point(request, "b", image)?;
    let [left, top] = [0, 1].map(|i| a[i].min(b[i]));
    let [right, bottom] = [0, 1].map(|i| a[i].max(b[i]));
    if mode == "Crop" {
        return Ok(
            imageops::crop_imm(image, left, top, right - left + 1, bottom - top + 1).to_image(),
        );
    }
    let mut result = image.clone();
    let [r, g, b_]: [u8; 3] = serde_json::from_value(request["color"].clone())?;
    let color = Rgba([r, g, b_, 255]);
    let weight = request["weight"]
        .as_u64()
        .filter(|w| (1..=15).contains(w))
        .context("Use a line weight of 1–15.")? as u32;
    match mode {
        "Line" => draw_line(&mut result, a, b, color, weight),
        "Box" => {
            for y in [top, bottom] {
                draw_line(&mut result, [left, y], [right, y], color, weight);
            }
            for x in [left, right] {
                draw_line(&mut result, [x, top], [x, bottom], color, weight);
            }
        }
        "Cover" | "Highlight" => {
            for y in top..=bottom {
                for x in left..=right {
                    let fill = if mode == "Cover" {
                        color
                    } else {
                        let [r, g, b] = color_at(image, [x, y]);
                        let mix =
                            |n: u8, i: usize| ((u16::from(n) + u16::from(color[i])) / 2) as u8;
                        Rgba([mix(r, 0), mix(g, 1), mix(b, 2), 255])
                    };
                    result.put_pixel(x, y, fill);
                }
            }
        }
        _ => bail!("Choose an editing tool."),
    }
    Ok(result)
}

fn extract_region(image: &RgbaImage, request: &Value) -> Result<Value> {
    requested(request)?;
    let mut input = if request["crop"] == true {
        let a = point(request, "a", image)?;
        let b = point(request, "b", image)?;
        imageops::crop_imm(
            image,
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[0].abs_diff(b[0]) + 1,
            a[1].abs_diff(b[1]) + 1,
        )
        .to_image()
    } else {
        image.clone()
    };
    for p in input.pixels_mut() {
        if p[3] < 255 {
            let [r, g, b, a] = p.0;
            let opaque = |v: u8| 255 - ((255 - u16::from(v)) * u16::from(a) / 255) as u8;
            *p = Rgba([opaque(r), opaque(g), opaque(b), 255]);
        }
    }
    let mode = field(request, "mode")?;
    if mode == "QR codes" {
        let codes = extract::qr(&input);
        return Ok(
            json!({"text":codes.join("\n\n"),"info":format!("{} codes · payloads are inert text",codes.len())}),
        );
    }
    let read = ocr::recognize(&input)?;
    let text = if mode == "Table" {
        extract::table(&read.words)
    } else {
        read.text
    };
    Ok(
        json!({"text":text,"info":format!("{} words · Windows OCR · {}",read.words.len(),read.language)}),
    )
}

#[derive(Default)]
struct Picture {
    image: RgbaImage,
    undo: VecDeque<RgbaImage>,
    redo: Vec<RgbaImage>,
    revision: u64,
}

impl Picture {
    fn state(&self) -> Result<Value> {
        Ok(
            json!({"size":self.image.dimensions(),"png":thumbnail(&self.image)?,"revision":self.revision,
            "undo":!self.undo.is_empty(),"redo":!self.redo.is_empty()}),
        )
    }

    fn change(&mut self, op: &str, request: &Value) -> Result<()> {
        match op {
            "image.undo" => self.redo.push(std::mem::replace(
                &mut self.image,
                self.undo.pop_back().context("No edits to undo.")?,
            )),
            "image.redo" => self.undo.push_back(std::mem::replace(
                &mut self.image,
                self.redo.pop().context("Nothing to redo.")?,
            )),
            "image.edit" => {
                let revised = edit(&self.image, request)?;
                self.undo
                    .push_back(std::mem::replace(&mut self.image, revised));
                self.redo.clear();
            }
            _ => bail!("Unknown image edit."),
        }
        while self.undo.len() > 24
            || self.undo.iter().map(|i| i.len()).sum::<usize>() > HISTORY_LIMIT
        {
            self.undo.pop_front();
        }
        self.revision += 1;
        Ok(())
    }
}

#[derive(Default)]
pub struct Images {
    work: HashMap<String, Picture>,
    revision: u64,
}

impl Images {
    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        let tool = field(request, "tool")?;
        ensure!(
            matches!(tool, "canvas" | "lens" | "spec" | "peek"),
            "Choose a picture tool."
        );
        if op == "image.clear" {
            self.work.remove(tool);
            return Ok(json!(true));
        }
        if matches!(op, "image.read" | "image.capture") {
            requested(request)?;
            let image = if op == "image.capture" {
                let Some(image) = select(request)? else {
                    return Ok(json!({"canceled":true}));
                };
                image
            } else {
                image_file(request)?
            };
            self.revision += 1;
            let picture = Picture {
                image,
                revision: self.revision,
                ..Default::default()
            };
            let state = picture.state()?;
            if tool != "peek" {
                self.work.insert(tool.to_owned(), picture);
            }
            return Ok(state);
        }
        let picture = self
            .work
            .get_mut(tool)
            .context("Load or select an image first.")?;
        ensure!(
            request["revision"] == picture.revision,
            "The image changed. Review it again."
        );
        match op {
            "image.inspect" => inspect(&picture.image, request),
            "image.extract" => extract_region(&picture.image, request),
            "image.edit" | "image.undo" | "image.redo" if tool == "canvas" => {
                picture.change(op, request)?;
                self.revision += 1;
                picture.revision = self.revision;
                picture.state()
            }
            "image.export" => {
                confirmed(request)?;
                files::write_new(request, &png(&picture.image)?, &["png"])
            }
            _ => bail!("Choose an available image action."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_versions_crop_cover_and_undo_use_real_pixels() -> Result<()> {
        let original = RgbaImage::from_pixel(4, 3, Rgba([123, 124, 125, 128]));
        let mut picture = Picture {
            image: original.clone(),
            ..Default::default()
        };
        picture.change(
            "image.edit",
            &json!({"mode":"Cover","a":[2,1],"b":[1,0],"color":[0,0,0],"weight":1}),
        )?;
        assert_eq!(picture.image[(2, 1)].0, [0, 0, 0, 255]);
        assert_eq!(span(&picture.image, [1, 1], 0, 0), 2);
        picture.change("image.edit", &json!({"mode":"Crop","a":[2,1],"b":[0,0]}))?;
        assert_eq!(picture.image.dimensions(), (3, 2));
        assert!(
            picture
                .change("image.edit", &json!({"mode":"Crop","a":[0,0],"b":[3,2]}))
                .is_err()
        );
        for _ in 0..2 {
            picture.change("image.undo", &json!({}))?;
        }
        assert_eq!(picture.image, original);
        picture.change("image.redo", &json!({}))?;
        assert_eq!(picture.image[(1, 0)].0, [0, 0, 0, 255]);
        Ok(())
    }
    #[test]
    fn image_extension_and_capture_consent_are_checked() -> Result<()> {
        let data = png(&RgbaImage::new(4, 2))?;
        assert!(decoder(&data, Path::new("x.JPG")).is_err());
        assert_eq!(decoder(&data, Path::new("x.png"))?.dimensions(), (4, 2));
        assert!(select(&json!({"requested":true})).is_err());
        Ok(())
    }
}
