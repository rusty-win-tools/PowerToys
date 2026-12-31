use crate::formats::{Content, Table, lines};
use anyhow::{Result, ensure};
use quick_xml::{Reader, events::Event};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
use zip::ZipArchive;

const EXPANDED: u64 = 8 << 20;
const MAX_TEXT: usize = 2 << 20;

fn archive(path: &Path) -> Result<ZipArchive<File>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len().min(65557);
    file.seek(SeekFrom::End(-(len as i64)))?;
    let mut tail = vec![0; len as usize];
    file.read_exact(&mut tail)?;
    let pos = tail
        .windows(22)
        .rposition(|w| w.starts_with(b"PK\x05\x06"))
        .ok_or_else(|| anyhow::anyhow!("ZIP directory not found."))?;
    let e = &tail[pos..];
    let entries = u16::from_le_bytes([e[10], e[11]]);
    let bytes = u32::from_le_bytes(e[12..16].try_into()?);
    ensure!(
        entries <= 50000 && bytes <= 16 << 20,
        "ZIP64 or oversized archive directory. Use Hex view for a bounded preview."
    );
    file.rewind()?;
    Ok(ZipArchive::new(file)?)
}
fn xml(zip: &mut ZipArchive<File>, name: &str, left: &mut u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let file = zip.by_name(name)?;
    ensure!(
        file.size() <= *left,
        "Document XML exceeds the 8 MiB preview limit."
    );
    file.take(*left + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= *left, "Document is too large.");
    *left -= data.len() as u64;
    Ok(data)
}
fn entity(e: &quick_xml::events::BytesRef<'_>) -> Result<String> {
    Ok(quick_xml::escape::unescape(&format!("&{};", e.decode()?))?.into_owned())
}

fn paragraphs(data: &[u8], open_document: bool) -> Result<(String, bool)> {
    let mut reader = Reader::from_reader(data);
    let mut result = String::new();
    let mut text = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) if e.local_name().as_ref() == b"t" => text = true,
            Event::End(e) => match e.local_name().as_ref() {
                b"p" | b"h" | b"table-row" => result.push('\n'),
                b"t" => text = false,
                b"tc" | b"table-cell" => result.push('\t'),
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                b"tab" => result.push('\t'),
                b"br" | b"line-break" => result.push('\n'),
                _ => {}
            },
            Event::Text(e) if text || open_document => result.push_str(&e.decode()?),
            Event::GeneralRef(e) if text || open_document => result.push_str(&entity(&e)?),
            Event::Eof => break,
            _ => {}
        }
        if result.len() >= MAX_TEXT {
            result.truncate(result.floor_char_boundary(MAX_TEXT));
            return Ok((result, true));
        }
    }
    Ok((result, false))
}
fn strings(data: &[u8]) -> Result<Vec<String>> {
    let mut reader = Reader::from_reader(data);
    let mut values = Vec::new();
    let mut value = String::new();
    let mut text = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) if e.local_name().as_ref() == b"t" => text = true,
            Event::Text(e) if text => value.push_str(&e.decode()?),
            Event::GeneralRef(e) if text => value.push_str(&entity(&e)?),
            Event::End(e) if e.local_name().as_ref() == b"t" => text = false,
            Event::End(e) if e.local_name().as_ref() == b"si" => {
                values.push(std::mem::take(&mut value));
                if values.len() >= 100_000 {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(values)
}
fn column(reference: &[u8]) -> usize {
    reference
        .iter()
        .copied()
        .take_while(u8::is_ascii_uppercase)
        .take(4)
        .fold(0usize, |a, b| a * 26 + usize::from(b - b'A' + 1))
        .saturating_sub(1)
}
fn sheet(data: &[u8], strings: &[String]) -> Result<(Table, bool)> {
    let mut reader = Reader::from_reader(data);
    let mut table = Table {
        columns: Vec::new(),
        rows: Vec::new(),
        paths: Vec::new(),
    };
    let mut row = Vec::new();
    let (mut shared, mut reading, mut value, mut col) = (false, false, String::new(), 0);
    let mut partial = false;
    let mut size = 0;
    let mut width = 0;
    loop {
        match reader.read_event()? {
            Event::Start(e) if e.local_name().as_ref() == b"c" => {
                value.clear();
                col = row.len();
                shared = false;
                for attr in e.attributes() {
                    let attr = attr?;
                    match attr.key.as_ref() {
                        b"t" => shared = attr.value.as_ref() == b"s",
                        b"r" => col = column(&attr.value),
                        _ => {}
                    }
                }
            }
            Event::Start(e) if matches!(e.local_name().as_ref(), b"v" | b"t") => reading = true,
            Event::Text(e) if reading => value.push_str(&e.decode()?),
            Event::GeneralRef(e) if reading => value.push_str(&entity(&e)?),
            Event::End(e) => match e.local_name().as_ref() {
                b"t" | b"v" => reading = false,
                b"c" if col < 64 => {
                    let cell = if shared {
                        value
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| strings.get(i))
                            .map_or("[unavailable]", String::as_str)
                    } else {
                        &value
                    };
                    let end = cell.floor_char_boundary(1024);
                    partial |= end < cell.len();
                    size += end;
                    if row.len() <= col {
                        row.resize(col + 1, String::new());
                    }
                    row[col] = cell[..end].to_string();
                }
                b"c" => partial = true,
                b"row" => {
                    width = width.max(row.len());
                    table.rows.push(std::mem::take(&mut row));
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        if table.rows.len() >= 5000 || size >= MAX_TEXT {
            partial = true;
            break;
        }
    }
    table.columns = (0..width).map(|i| format!("Column {}", i + 1)).collect();
    Ok((table, partial))
}
pub fn read(path: &Path, ext: &str) -> Result<(Content, String, bool)> {
    let mut zip = archive(path)?;
    let mut left = EXPANDED;
    if ext == "xlsx" {
        let strings = if zip.index_for_name("xl/sharedStrings.xml").is_some() {
            strings(&xml(&mut zip, "xl/sharedStrings.xml", &mut left)?)?
        } else {
            Vec::new()
        };
        let (table, partial) = sheet(
            &xml(&mut zip, "xl/worksheets/sheet1.xml", &mut left)?,
            &strings,
        )?;
        return Ok((
            Content::Table(table),
            "Excel   /   First worksheet".into(),
            partial,
        ));
    }
    if matches!(ext, "docx" | "odt" | "odp" | "ods" | "pptx") {
        let mut partial;
        let mut text = String::new();
        if ext == "pptx" {
            let mut slides: Vec<_> = zip
                .file_names()
                .filter_map(|name| {
                    name.strip_prefix("ppt/slides/slide")?
                        .strip_suffix(".xml")?
                        .parse::<u32>()
                        .ok()
                })
                .collect();
            slides.sort_unstable();
            partial = slides.len() > 100;
            for slide in slides.into_iter().take(100) {
                let xml = xml(&mut zip, &format!("ppt/slides/slide{slide}.xml"), &mut left)?;
                let (body, short) = paragraphs(&xml, false)?;
                text.push_str(&format!("Slide {slide}\n{body}\n"));
                if short || text.len() >= MAX_TEXT {
                    partial = true;
                    break;
                }
            }
        } else {
            let name = if ext == "docx" {
                "word/document.xml"
            } else {
                "content.xml"
            };
            (text, partial) = paragraphs(&xml(&mut zip, name, &mut left)?, ext != "docx")?;
        }
        let (lines, short) = lines(&text);
        return Ok((
            Content::Text(lines),
            format!("{}   /   Text preview", ext.to_uppercase()),
            partial || short,
        ));
    }
    let mut table = Table {
        columns: vec!["Entry".into(), "Size".into(), "Packed".into()],
        rows: Vec::new(),
        paths: Vec::new(),
    };
    for i in 0..zip.len().min(5000) {
        let file = zip.by_index_raw(i)?;
        table.rows.push(vec![
            file.name().chars().take(512).collect(),
            pulse_ui::bytes(file.size()),
            pulse_ui::bytes(file.compressed_size()),
        ]);
    }
    Ok((
        Content::Table(table),
        format!("Archive   /   {} entries", zip.len()),
        zip.len() > 5000,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_runs_entities_and_sparse_cells() {
        let word = br#"<w:p><w:t>Hello &amp; </w:t><w:t>friends</w:t></w:p>"#;
        assert_eq!(paragraphs(word, false).unwrap().0, "Hello & friends\n");
        let shared = strings(b"<si><t>Example</t></si>").unwrap();
        let (table, short) = sheet(
            br#"<row><c r="B3" t="s"><v>0</v></c><c r="D3"><v>9</v></c></row>"#,
            &shared,
        )
        .unwrap();
        assert!(!short);
        assert_eq!(table.rows[0], ["", "Example", "", "9"]);
    }
}
