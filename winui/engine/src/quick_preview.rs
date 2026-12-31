use super::{field, files, images, requested};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, Local};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use rusty_powertoys_engine::{archive, formats::Content, local};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{Cursor, Read},
    os::windows::fs::MetadataExt,
    path::Path,
};

fn image(path: &Path, ext: &str) -> Result<Value> {
    if ext == "svg" {
        let data = files::read(path, 4 << 20)?;
        let mut options = resvg::usvg::Options::default();
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        options.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
        let tree = resvg::usvg::Tree::from_str(std::str::from_utf8(&data)?, &options)?;
        let size = tree.size();
        let scale = (2048. / size.width().max(size.height())).min(4.);
        let width = (size.width() * scale).ceil().clamp(1., 2048.) as u32;
        let height = (size.height() * scale).ceil().clamp(1., 2048.) as u32;
        let mut canvas =
            resvg::tiny_skia::Pixmap::new(width, height).context("Invalid SVG dimensions.")?;
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut canvas.as_mut(),
        );
        return Ok(
            json!({"png":STANDARD.encode(canvas.encode_png()?),"info":"SVG • external images disabled"}),
        );
    }
    let data = files::read(path, 96 << 20)?;
    let format = ImageFormat::from_extension(ext).context("Choose a supported picture file.")?;
    let mut reader = ImageReader::with_format(Cursor::new(&data), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(160 << 20);
    limits.max_image_width = Some(32768);
    limits.max_image_height = Some(32768);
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
    let mut picture = DynamicImage::from_decoder(decoder)?;
    if let Some(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    let png = images::thumbnail(&picture.into_rgba8())?;
    Ok(json!({"png":png,"info":format!("{w} × {h} px   ·   Scaled preview")}))
}

fn list(path: &Path) -> Result<Value> {
    let mut rows = vec![];
    let mut skipped = 0;
    let mut capped = false;
    for (i, child) in fs::read_dir(path)?.enumerate() {
        if i >= 5000 {
            capped = true;
            break;
        }
        let Ok(child) = child else {
            skipped += 1;
            continue;
        };
        let Ok(meta) = child.metadata() else {
            skipped += 1;
            continue;
        };
        if !local::permitted(meta.file_attributes()) {
            skipped += 1;
            continue;
        }
        let name = child.file_name().to_string_lossy().into_owned();
        rows.push(if meta.is_dir() {
            format!("Folder\t{name}")
        } else {
            format!("File\t{name}\t{} B", meta.len())
        });
    }
    rows.sort_unstable();
    Ok(
        json!({"text": rows.join("\r\n"),"info":format!("Folder   ·   {} entries   ·   {skipped} skipped",rows.len()),"truncated":capped}),
    )
}

fn table(rows: impl IntoIterator<Item = Vec<String>>) -> String {
    rows.into_iter()
        .map(|cells| {
            cells
                .iter()
                .map(|cell| cell.replace(['\t', '\r', '\n'], " "))
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn delimited(input: &str, delimiter: u8) -> Result<Value> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(input.as_bytes());
    let mut rows = vec![];
    let mut shortened = false;
    for record in reader.records() {
        if rows.len() >= 5001 {
            shortened = true;
            break;
        }
        let record = record?;
        shortened |= record.len() > 64;
        rows.push(
            record
                .iter()
                .take(64)
                .map(|cell| {
                    let end = cell.floor_char_boundary(1024);
                    shortened |= end != cell.len();
                    cell[..end].to_owned()
                })
                .collect::<Vec<_>>(),
        );
    }
    Ok(
        json!({"info":format!("Table   ·   {} rows",rows.len()),"text":table(rows),"truncated":shortened}),
    )
}

fn media_type(header: &[u8], ext: &str) -> Option<&'static str> {
    match ext {
        "mp4" | "m4v" | "mov" | "m4a" if header.get(4..8) == Some(b"ftyp") => {
            Some(if ext == "m4a" {
                "audio/mp4"
            } else {
                "video/mp4"
            })
        }
        "mkv" | "webm" if header.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) => Some(if ext == "mkv" {
            "video/x-matroska"
        } else {
            "video/webm"
        }),
        "avi" if header.starts_with(b"RIFF") && header.get(8..12) == Some(b"AVI ") => {
            Some("video/x-msvideo")
        }
        "wav" if header.starts_with(b"RIFF") && header.get(8..12) == Some(b"WAVE") => {
            Some("audio/wav")
        }
        "mp3"
            if header.starts_with(b"ID3")
                || matches!(header, [0xff, n, ..] if n & 0xe0 == 0xe0) =>
        {
            Some("audio/mpeg")
        }
        "aac" if matches!(header, [0xff,n,..] if n & 0xf6 == 0xf0) => Some("audio/aac"),
        "ogg" | "opus" if header.starts_with(b"OggS") => Some("audio/ogg"),
        "flac" if header.starts_with(b"fLaC") => Some("audio/flac"),
        "wma" | "wmv" if header.starts_with(&[0x30, 0x26, 0xb2, 0x75, 0x8e, 0x66, 0xcf, 0x11]) => {
            Some(if ext == "wma" {
                "audio/x-ms-wma"
            } else {
                "video/x-ms-wmv"
            })
        }
        _ => None,
    }
}

#[derive(Default)]
pub struct Preview {
    // Keep paths stable between Rust validation and Windows opening the local media stream.
    locks: Vec<File>,
}

impl Preview {
    pub fn read(&mut self, request: &Value) -> Result<Value> {
        self.locks.clear();
        if request["op"] == "file.mediaOpened" {
            return Ok(json!(true));
        }
        requested(request)?;
        let folder = request["folder"] == true;
        let path = files::paths(request, 1, folder)?.remove(0);
        let mut locks = local::parents(&path)?;
        let item = local::open(&path, folder, false)?;
        let metadata = item.metadata()?;
        locks.push(item);
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let ext = ext.as_str();
        let mode = field(request, "mode")?;
        if mode == "Details" {
            let when = |date: std::io::Result<std::time::SystemTime>| {
                date.map(|dt| DateTime::<Local>::from(dt).to_rfc3339())
                    .unwrap_or_else(|_| "Unavailable".into())
            };
            return Ok(
                json!({"text":format!("{}\r\nSize: {} B\r\nCreated: {}\r\nModified: {}\r\nRead only: {}", path.display(),metadata.len(),when(metadata.created()),when(metadata.modified()),metadata.permissions().readonly()),"info":"Local metadata"}),
            );
        }
        if folder {
            ensure!(
                mode == "Auto" && path.parent().is_some(),
                "Choose Auto or Details for a local folder."
            );
            return list(&path);
        }
        if mode == "Image"
            || mode == "Auto" && (ImageFormat::from_extension(ext).is_some() || ext == "svg")
        {
            return image(&path, ext);
        }
        if mode == "PDF" || mode == "Auto" && ext == "pdf" {
            ensure!(ext == "pdf", "Choose a PDF.");
            let data = files::read(&path, 16 << 20)?;
            ensure!(
                data.starts_with(b"%PDF-"),
                "Choose a PDF with a valid header."
            );
            return Ok(json!({"pdf":STANDARD.encode(data)}));
        }
        if mode == "Media"
            || mode == "Auto"
                && matches!(
                    ext,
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
                )
        {
            let mut header = vec![];
            local::open(&path, false, true)?
                .take(16)
                .read_to_end(&mut header)?;
            let mime = media_type(&header, ext)
                .context("Choose a local media file with a recognized file header.")?;
            self.locks = locks;
            return Ok(json!({"media":mime}));
        }
        if mode != "Auto" {
            bail!("Choose an available preview type.");
        }
        if matches!(
            ext,
            "zip"
                | "docx"
                | "xlsx"
                | "pptx"
                | "odt"
                | "ods"
                | "odp"
                | "epub"
                | "jar"
                | "apk"
                | "nupkg"
        ) {
            ensure!(
                metadata.len() <= 512 << 20,
                "Archive exceeds the 512 MiB preview limit."
            );
            let (body, info, shortened) = archive::read(&path, ext)?;
            let text = match body {
                Content::Text(lines) => lines.join("\r\n"),
                Content::Table(data) => table(std::iter::once(data.columns).chain(data.rows)),
            };
            return Ok(json!({"text":text,"info":info,"truncated":shortened}));
        }
        if matches!(ext, "csv" | "tsv" | "json") && metadata.len() <= 2 << 20 {
            let raw = files::text_file(&path, 2 << 20)?;
            if ext != "json" {
                return delimited(&raw, if ext == "csv" { b',' } else { b'\t' });
            }
            if let Ok(value) = serde_json::from_str::<Value>(&raw) {
                let text = serde_json::to_string_pretty(&value)?;
                if text.len() <= 2 << 20 {
                    return Ok(json!({"text":text,"info":"Formatted JSON"}));
                }
            }
        }
        files::peek(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_previews_are_bounded_and_playlists_are_not_media() -> Result<()> {
        let csv = delimited("a,b\r\n1,\"second, line\ncontinued\"", b',')?;
        assert_eq!(csv["text"], "a\tb\r\n1\tsecond, line continued");
        let long_cell = "é".repeat(513);
        let truncated = delimited(&long_cell, b'\t')?;
        assert_eq!(truncated["text"], "é".repeat(512));
        assert_eq!(truncated["truncated"], true);
        assert_eq!(media_type(b"RIFF\0\0\0\0WAVE", "wav"), Some("audio/wav"));
        assert!(media_type(b"#EXTM3U\r\nhttps://example.invalid/", "mp4").is_none());
        assert!(Preview::default().read(&json!({"mode":"Media"})).is_err());
        Ok(())
    }

    #[test]
    fn local_preview_respects_the_requested_format_and_keeps_folder_reads_shallow() -> Result<()> {
        let mut preview = Preview::default();
        let root = std::env::current_dir()?;
        let mut request = json!({"mode":"Auto","requested":true,"paths":[root.join("Cargo.toml")]});
        assert!(
            preview.read(&request)?["text"]
                .as_str()
                .unwrap()
                .contains("[package]")
        );
        for mode in ["Image", "PDF", "Media"] {
            request["mode"] = json!(mode);
            assert!(preview.read(&request).is_err());
            assert!(preview.locks.is_empty());
        }
        request["folder"] = json!(true);
        request["paths"] = json!([root.join("vision")]);
        assert!(preview.read(&request).is_err());
        request["mode"] = json!("Auto");
        let listing = preview.read(&request)?;
        let text = listing["text"].as_str().unwrap();
        assert!(text.contains("Folder\tsrc") && text.contains("File\tCargo.toml"));
        assert!(!text.contains("lib.rs"));
        Ok(())
    }
}
