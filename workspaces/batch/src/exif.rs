use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashSet,
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    ops::Range,
};

pub const ORIGINAL: u16 = 0x9003;
const DIGITIZED: u16 = 0x9004;
const MODIFIED: u16 = 0x0132;
const MAX_HEADER: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub tag: u16,
    pub position: u64,
    pub value: [u8; 19],
}

impl Slot {
    pub fn name(&self) -> &'static str {
        match self.tag {
            ORIGINAL => "DateTimeOriginal",
            DIGITIZED => "DateTimeDigitized",
            _ => "DateTime",
        }
    }
}

fn bytes<const N: usize>(reader: &mut impl Read) -> Result<[u8; N]> {
    let mut buf = [0; N];
    reader.read_exact(&mut buf).context("Truncated JPEG")?;
    Ok(buf)
}

/// Read bounded header segments, not matches for date-like text in pixels or XMP.
pub fn slots(file: &File) -> Result<Vec<Slot>> {
    let mut input = BufReader::new(file);
    input.rewind()?;
    ensure!(bytes::<2>(&mut input)? == [0xff, 0xd8], "Not a JPEG");
    let end = input.seek(SeekFrom::End(-2))?;
    ensure!(
        bytes::<2>(&mut input)? == [0xff, 0xd9],
        "Incomplete JPEG or trailing data"
    );
    input.seek(SeekFrom::Start(2))?;
    let mut result = None;
    let mut frame = false;
    for _ in 0..1024 {
        ensure!(bytes::<1>(&mut input)? == [0xff], "Invalid JPEG marker");
        let mut marker = bytes::<1>(&mut input)?[0];
        let mut padding = 0;
        while marker == 0xff {
            padding += 1;
            ensure!(padding <= 1024, "Excessive JPEG marker padding");
            marker = bytes::<1>(&mut input)?[0];
        }
        ensure!(
            !matches!(marker, 0 | 1 | 0xd0..=0xd9),
            "Unexpected JPEG marker"
        );
        let size = u16::from_be_bytes(bytes(&mut input)?) as usize;
        let start = input.stream_position()?;
        ensure!(size >= 2, "Invalid JPEG segment length");
        let next = start + (size - 2) as u64;
        ensure!(
            next <= end && next <= MAX_HEADER,
            "Truncated or oversized JPEG header"
        );
        match marker {
            0xda => {
                ensure!(frame && size >= 8 && next < end, "Invalid JPEG scan");
                return result.context("No EXIF block before the image scan");
            }
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                ensure!(size >= 11 && !frame, "Invalid JPEG frame");
                frame = true;
            }
            0xe1 => {
                let mut segment = vec![0; size - 2];
                input.read_exact(&mut segment)?;
                if segment.starts_with(b"Exif") {
                    ensure!(
                        result.is_none(),
                        "Multiple EXIF blocks; cannot choose safely"
                    );
                    let data = segment
                        .strip_prefix(b"Exif\0\0")
                        .context("Invalid EXIF signature")?;
                    result = Some(Tiff::read(data, start + 6)?);
                }
                continue;
            }
            _ => {}
        }
        input.seek(SeekFrom::Start(next))?;
    }
    bail!("Too many JPEG segments")
}

struct Tiff<'a> {
    data: &'a [u8],
    little: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Directory {
    Main,
    Photo,
    Other,
}

#[derive(Default)]
struct Layout {
    pending: Vec<(usize, Directory)>,
    protected: Vec<Range<usize>>,
    dates: Vec<(u16, Range<usize>)>,
}

impl<'a> Tiff<'a> {
    fn read(data: &'a [u8], base: u64) -> Result<Vec<Slot>> {
        let little = match data.get(..4) {
            Some(b"II\x2a\0") => true,
            Some(b"MM\0\x2a") => false,
            _ => bail!("Invalid EXIF byte order or TIFF header"),
        };
        let tiff = Self { data, little };
        let mut layout = Layout::default();
        layout.protected.push(0..8);
        layout.pending.push((tiff.long(4)?, Directory::Main));
        let mut visited = HashSet::new();
        while let Some((at, kind)) = layout.pending.pop() {
            ensure!(
                at >= 8 && visited.len() < 16 && visited.insert(at),
                "Invalid or cyclic EXIF directories"
            );
            tiff.directory(at, kind, &mut layout)?;
        }
        ensure!(
            layout.dates.iter().any(|d| d.0 == ORIGINAL),
            "Missing DateTimeOriginal; capture time not inferred"
        );
        let mut slots = Vec::new();
        for (tag, range) in layout.dates {
            // All other tag payloads, directory records, thumbnails and already
            // accepted dates are off limits, even when an offset aliases them.
            ensure!(
                !layout
                    .protected
                    .iter()
                    .any(|r| range.start < r.end && r.start < range.end),
                "Date field overlaps other EXIF data"
            );
            let text = &data[range.clone()];
            ensure!(text[19] == 0, "Unterminated EXIF date");
            slots.push(Slot {
                tag,
                position: base + range.start as u64,
                value: text[..19].try_into()?,
            });
            layout.protected.push(range);
        }
        slots.sort_by_key(|slot| slot.tag != ORIGINAL);
        Ok(slots)
    }

    fn range(&self, start: usize, size: usize) -> Result<Range<usize>> {
        let end = start.checked_add(size).context("EXIF offset overflow")?;
        ensure!(end <= self.data.len(), "EXIF offset outside APP1 segment");
        Ok(start..end)
    }

    fn short(&self, at: usize) -> Result<u16> {
        let value = self.data[self.range(at, 2)?].try_into()?;
        Ok(if self.little {
            u16::from_le_bytes(value)
        } else {
            u16::from_be_bytes(value)
        })
    }

    fn long(&self, at: usize) -> Result<usize> {
        let value = self.data[self.range(at, 4)?].try_into()?;
        Ok(if self.little {
            u32::from_le_bytes(value)
        } else {
            u32::from_be_bytes(value)
        } as usize)
    }

    fn directory(&self, at: usize, kind: Directory, layout: &mut Layout) -> Result<()> {
        let count = self.short(at)? as usize;
        let records = self.range(at, 2 + count * 12 + 4)?;
        let next = self.long(records.end - 4)?;
        layout.protected.push(records);
        if next != 0 {
            ensure!(
                kind == Directory::Main,
                "Unsupported chain of EXIF directories"
            );
            layout.pending.push((next, Directory::Other));
        }
        let (mut thumbnail, mut length) = (None, None);
        let mut seen = HashSet::new();
        for i in 0..count {
            let pos = at + 2 + i * 12;
            let tag = self.short(pos)?;
            ensure!(seen.insert(tag), "Duplicate EXIF tag {tag:04X}");
            let ty = self.short(pos + 2)?;
            let width = match ty {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 => 4,
                5 | 10 | 12 => 8,
                _ => bail!("Unsupported TIFF field type {ty}"),
            };
            let n = self.long(pos + 4)?;
            let size = n.checked_mul(width).context("EXIF data length overflow")?;
            let offset = self.long(pos + 8)?;
            match tag {
                ORIGINAL | DIGITIZED | MODIFIED if kind != Directory::Other => {
                    ensure!(
                        ty == 2 && n == 20,
                        "Expected a fixed-length ASCII EXIF date"
                    );
                    ensure!(
                        !layout.dates.iter().any(|d| d.0 == tag),
                        "Ambiguous duplicate EXIF date"
                    );
                    layout.dates.push((tag, self.range(offset, size)?));
                }
                0x8769 | 0x8825 | 0xa005 | 0x0201 | 0x0202 => {
                    ensure!(
                        ty == 4 && n == 1,
                        "Invalid EXIF pointer or thumbnail length"
                    );
                    match tag {
                        0x0201 => thumbnail = Some(offset),
                        0x0202 => length = Some(offset),
                        0x8769 if kind == Directory::Main => {
                            layout.pending.push((offset, Directory::Photo))
                        }
                        _ => layout.pending.push((offset, Directory::Other)),
                    }
                }
                0x0111 | 0x0117 | 0x0144 | 0x0145 | 0x014a => {
                    bail!("Unsupported EXIF strips, tiles or sub-images")
                }
                _ if size > 4 => layout.protected.push(self.range(offset, size)?),
                _ => {}
            }
        }
        match (thumbnail, length) {
            (None, None) => {}
            (Some(start), Some(len)) => layout.protected.push(self.range(start, len)?),
            _ => bail!("Incomplete EXIF thumbnail location"),
        }
        Ok(())
    }
}
