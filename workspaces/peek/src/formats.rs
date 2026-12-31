use anyhow::{Context, Result, ensure};
use image::{ImageDecoder, ImageFormat, ImageReader};
use pulse_ui::egui::ColorImage;
use resvg::{tiny_skia, usvg};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

const TEXT_LIMIT: usize = 2 << 20;
const HEX_LIMIT: usize = 128 << 10;
pub struct Document {
    pub path: PathBuf,
    pub bytes: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub readonly: bool,
    pub summary: String,
    pub shortened: bool,
    pub pages: u32,
    pub page: u32,
    pub body: Content,
}
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub paths: Vec<PathBuf>,
}
pub enum Content {
    Image(ColorImage),
    Text(Vec<String>),
    Table(Table),
    Media,
}

fn prefix(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path)?
        .take(limit as u64)
        .read_to_end(&mut data)?;
    Ok(data)
}

pub fn raster(bytes: &[u8], hint: Option<ImageFormat>) -> Result<(ColorImage, String)> {
    let mut reader = ImageReader::new(Cursor::new(bytes));
    if let Some(format) = hint {
        reader.set_format(format);
    }
    reader = reader.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(160 << 20);
    limits.max_image_width = Some(32_768);
    limits.max_image_height = Some(32_768);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0
            && h > 0
            && u64::from(w) * u64::from(h) <= 32_000_000
            && decoder.total_bytes() <= 144 << 20,
        "Image exceeds the 32 MP preview limit."
    );
    let orientation = decoder.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    if let Some(orientation) = orientation {
        img.apply_orientation(orientation);
    }
    let info = format!("{} x {} pixels", img.width(), img.height());
    if img.width() > 3072 || img.height() > 3072 {
        img = img.thumbnail(3072, 3072);
    }
    let data = img.into_rgba8();
    Ok((
        ColorImage::from_rgba_unmultiplied([data.width() as usize, data.height() as usize], &data),
        info,
    ))
}
fn svg(bytes: &[u8]) -> Result<(ColorImage, String)> {
    let mut options = usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
    let fonts = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_default()).join("Fonts");
    for name in ["segoeui.ttf", "arial.ttf", "times.ttf", "consola.ttf"] {
        let _ = options.fontdb_mut().load_font_file(fonts.join(name));
    }
    options.font_family = "Segoe UI".to_owned();
    let tree = usvg::Tree::from_str(std::str::from_utf8(bytes)?, &options)?;
    let s = tree.size();
    let scale = (2048. / s.width().max(s.height())).min(4.);
    let w = (s.width() * scale).ceil().clamp(1., 2048.) as u32;
    let h = (s.height() * scale).ceil().clamp(1., 2048.) as u32;
    let mut canvas = tiny_skia::Pixmap::new(w, h).context("Invalid SVG dimensions")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut canvas.as_mut(),
    );
    Ok((
        ColorImage::from_rgba_premultiplied([w as usize, h as usize], canvas.data()),
        format!("Vector   /   {} x {}", s.width(), s.height()),
    ))
}

fn text(data: &[u8], partial: bool) -> Option<String> {
    let mut value = if data.starts_with(&[255, 254]) || data.starts_with(&[254, 255]) {
        let little = data[0] == 255;
        let units = data[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| {
                if little {
                    u16::from_le_bytes(b)
                } else {
                    u16::from_be_bytes(b)
                }
            })
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&units)
    } else {
        let bytes = data.strip_prefix(&[239, 187, 191]).unwrap_or(data);
        if bytes.contains(&0) {
            return None;
        }
        match std::str::from_utf8(bytes) {
            Ok(v) => v.to_string(),
            Err(e) if partial && e.error_len().is_none() => {
                std::str::from_utf8(&bytes[..e.valid_up_to()])
                    .ok()?
                    .to_owned()
            }
            _ => return None,
        }
    };
    if value
        .chars()
        .take(4096)
        .filter(|c| c.is_control() && !c.is_whitespace())
        .count()
        > 3
    {
        return None;
    }
    if value.contains('\r') {
        value = value.replace("\r\n", "\n").replace('\r', "\n");
    }
    Some(value)
}
pub fn lines(s: &str) -> (Vec<String>, bool) {
    let mut output = Vec::new();
    for mut line in s.lines() {
        while line.len() > 4096 {
            if output.len() >= 50000 {
                return (output, true);
            }
            let end = line.floor_char_boundary(4096);
            output.push(line[..end].to_owned());
            line = &line[end..];
        }
        if output.len() >= 50000 {
            return (output, true);
        }
        output.push(line.to_owned());
    }
    (output, false)
}
fn hex(data: &[u8]) -> Vec<String> {
    use std::fmt::Write;
    data.chunks(16)
        .enumerate()
        .map(|(row, chunk)| {
            let mut line = format!("{:08X}   ", row * 16);
            for i in 0..16 {
                if i == 8 {
                    line.push(' ');
                }
                if let Some(b) = chunk.get(i) {
                    let _ = write!(line, "{b:02X} ");
                } else {
                    line.push_str("   ");
                }
            }
            line.push_str("  ");
            for &b in chunk {
                line.push(if (32..127).contains(&b) {
                    b as char
                } else {
                    '.'
                });
            }
            line
        })
        .collect()
}
fn delimited(s: &str, delimiter: u8) -> Result<(Table, bool)> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(s.as_bytes());
    let mut shortened = false;
    let mut rows = Vec::new();
    let mut width = 0;
    for record in reader.records() {
        if rows.len() >= 5001 {
            shortened = true;
            break;
        }
        let record = record?;
        shortened |= record.len() > 64;
        let row: Vec<_> = record
            .iter()
            .take(64)
            .map(|cell| {
                let end = cell.floor_char_boundary(1024);
                shortened |= end < cell.len();
                cell[..end].replace(['\n', '\r'], " ")
            })
            .collect();
        width = width.max(row.len());
        rows.push(row);
    }
    let mut columns = if rows.is_empty() {
        Vec::new()
    } else {
        rows.remove(0)
    };
    while columns.len() < width {
        columns.push(format!("Column {}", columns.len() + 1));
    }
    Ok((
        Table {
            columns,
            rows,
            paths: Vec::new(),
        },
        shortened,
    ))
}
fn directory(path: &Path) -> Result<(Table, bool)> {
    let mut entries = Vec::new();
    let mut partial = false;
    for entry in fs::read_dir(path)? {
        if entries.len() == 5000 {
            partial = true;
            break;
        }
        let Ok(entry) = entry else {
            partial = true;
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            partial = true;
            continue;
        };
        entries.push((
            !meta.is_dir(),
            entry.file_name().to_string_lossy().to_string(),
            meta.len(),
            entry.path(),
        ));
    }
    entries.sort_unstable_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    let mut table = Table {
        columns: vec!["Name".into(), "Type".into(), "Size".into()],
        rows: Vec::new(),
        paths: Vec::new(),
    };
    for (file, name, len, path) in entries {
        table.rows.push(vec![
            name,
            if file { "File".into() } else { "Folder".into() },
            if file {
                pulse_ui::bytes(len)
            } else {
                String::new()
            },
        ]);
        table.paths.push(path);
    }
    Ok((table, partial))
}

struct Limited(Vec<u8>);
impl Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() + self.0.len() > TEXT_LIMIT {
            return Err(std::io::Error::other("Formatted output too large."));
        }
        self.0.write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn pretty_json(s: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(s).ok()?;
    let mut writer = Limited(Vec::new());
    serde_json::to_writer_pretty(&mut writer, &value).ok()?;
    String::from_utf8(writer.0).ok()
}

pub fn read(
    path: PathBuf,
    page: Option<u32>,
    raw: bool,
    pdf: &mut Option<crate::platform::Pdf>,
) -> Result<Document> {
    if page.is_none() || raw {
        *pdf = None;
    }
    let meta = fs::metadata(&path)?;
    let size = meta.len();
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut doc = Document {
        path: path.clone(),
        bytes: size,
        modified: meta.modified().ok(),
        created: meta.created().ok(),
        readonly: meta.permissions().readonly(),
        summary: String::new(),
        shortened: false,
        pages: 1,
        page: 0,
        body: Content::Text(Vec::new()),
    };
    if meta.is_dir() {
        let (table, partial) = directory(&path)?;
        doc.shortened = partial;
        doc.summary = format!("Folder   /   {} entries", table.rows.len());
        doc.body = Content::Table(table);
    } else if raw {
        doc.body = Content::Text(hex(&prefix(&path, HEX_LIMIT)?));
        doc.summary = "Hexadecimal".into();
        doc.shortened = size > HEX_LIMIT as u64;
    } else if ext == "pdf" {
        let (pixels, number, pages) = crate::platform::pdf(&path, page.unwrap_or(0), &meta, pdf)?;
        doc.body = Content::Image(pixels);
        doc.summary = format!("PDF   /   {} pages", pages);
        doc.pages = pages;
        doc.page = number;
    } else if matches!(
        ext.as_str(),
        "mp4"
            | "mov"
            | "mkv"
            | "avi"
            | "webm"
            | "wmv"
            | "m4v"
            | "mp3"
            | "wav"
            | "m4a"
            | "flac"
            | "aac"
            | "ogg"
            | "wma"
            | "opus"
    ) {
        doc.body = Content::Media;
        doc.summary = "Windows Media Foundation".into();
    } else if let Some(format) = ImageFormat::from_extension(&ext) {
        ensure!(size <= 96 << 20, "Image exceeds the 96 MiB input limit.");
        let (pixels, info) = raster(&prefix(&path, 96 << 20)?, Some(format))?;
        doc.summary = info;
        doc.body = Content::Image(pixels);
    } else if ext == "svg" {
        ensure!(size <= 4 << 20, "SVG exceeds the 4 MiB input limit.");
        let (pixels, info) = svg(&prefix(&path, 4 << 20)?)?;
        doc.summary = info;
        doc.body = Content::Image(pixels);
    } else if matches!(
        ext.as_str(),
        "zip" | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "epub" | "jar" | "apk" | "nupkg"
    ) {
        (doc.body, doc.summary, doc.shortened) = crate::archive::read(&path, &ext)?;
    } else {
        let data = prefix(&path, TEXT_LIMIT)?;
        doc.shortened = size > data.len() as u64;
        if let Some(mut s) = text(&data, doc.shortened) {
            if matches!(ext.as_str(), "csv" | "tsv") {
                let (table, partial) = delimited(&s, if ext == "csv" { b',' } else { b'\t' })?;
                doc.summary = format!(
                    "Table   /   {} rows   /   {} columns",
                    table.rows.len(),
                    table.columns.len()
                );
                doc.body = Content::Table(table);
                doc.shortened |= partial;
            } else {
                if ext == "json"
                    && !doc.shortened
                    && let Some(pretty) = pretty_json(&s)
                {
                    s = pretty;
                }
                let (lines, partial) = lines(&s);
                doc.summary = format!("Text   /   {} lines", lines.len());
                doc.shortened |= partial;
                doc.body = Content::Text(lines);
            }
        } else {
            doc.summary = "Binary   /   Hexadecimal".into();
            doc.shortened = size > HEX_LIMIT as u64;
            doc.body = Content::Text(hex(&data[..data.len().min(HEX_LIMIT)]));
        }
    }
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_boundaries_and_quoted_csv() {
        assert_eq!(text(b"\xff\xfeA\x00\x0a\x00", false).unwrap(), "A\n");
        assert!(text(b"\0\x01\x02", false).is_none());
        assert_eq!(text(b"word\xe2\x82", true).unwrap(), "word");
        let (table, partial) = delimited("a,b\r\n1,\"text, more\nand a line\"", b',').unwrap();
        assert_eq!(table.rows[0], ["1", "text, more and a line"]);
        assert!(!partial);
        let (lines, partial) = lines(&"\u{2605}".repeat(2500));
        assert_eq!(lines.concat(), "\u{2605}".repeat(2500));
        assert!(!partial);
        assert!(hex(&[0x00, b'A', 0xff])[0].ends_with(".A."));
    }
    #[test]
    fn vector_and_raster_previews_respect_dimensions() {
        let svg=br#"<svg xmlns="http://www.w3.org/2000/svg" width="5000" height="2500"><rect width="100%" height="100%" fill="red"/></svg>"#;
        let (preview, _) = super::svg(svg).unwrap();
        assert_eq!(preview.size, [2048, 1024]);
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(12, 7)
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        assert_eq!(raster(&out.into_inner(), None).unwrap().0.size, [12, 7]);
        assert!(raster(b"not an image", Some(ImageFormat::Png)).is_err());
    }
}
