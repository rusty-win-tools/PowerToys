use crate::ocr::{self, Word};
use image::{GrayImage, RgbaImage, imageops};
use std::fmt::Write;

struct Cell {
    left: u32,
    right: u32,
    value: String,
}

fn cells(row: &[&Word]) -> Vec<Cell> {
    let mut heights: Vec<_> = row.iter().map(|w| w.rect.height()).collect();
    let height = *heights.select_nth_unstable(row.len() / 2).1;
    let mut widths: Vec<_> = row
        .iter()
        .map(|w| w.rect.width() / (w.text.chars().count() as u32).max(1))
        .collect();
    let glyph = *widths.select_nth_unstable(row.len() / 2).1;
    let gutter = (height * 4 / 5).max((glyph * 2).min(height)).max(3);
    let mut cells: Vec<Cell> = Vec::new();
    for word in row {
        let value = word.text.replace(['\t', '\r', '\n'], " ");
        if let Some(last) = cells.last_mut()
            && word.rect.left.saturating_sub(last.right) < gutter
        {
            last.value.push(' ');
            last.value.push_str(&value);
            last.right = last.right.max(word.rect.right);
        } else {
            cells.push(Cell {
                left: word.rect.left,
                right: word.rect.right,
                value,
            });
        }
    }
    cells
}

pub fn table(words: &[Word]) -> String {
    let rows: Vec<_> = ocr::rows(words).iter().map(|row| cells(row)).collect();
    let Some(columns) = rows.iter().map(Vec::len).max() else {
        return String::new();
    };

    // Infer separators from the intersection of gutters in complete rows. The
    // median centre is more useful when long cells cross that intersection.
    let mut separators = Vec::new();
    for i in 1..columns {
        let (mut end, mut start) = (0, u32::MAX);
        let mut midpoints = Vec::new();
        for row in rows.iter().filter(|row| row.len() == columns) {
            let (a, b) = (row[i - 1].right, row[i].left);
            end = end.max(a);
            start = start.min(b);
            midpoints.push((a + b) / 2);
        }
        let middle = midpoints.len() / 2;
        separators.push(if end <= start {
            (end + start) / 2
        } else {
            *midpoints.select_nth_unstable(middle).1
        });
    }
    separators.sort_unstable();
    let mut tsv = String::new();
    for (index, row) in rows.into_iter().enumerate() {
        if index != 0 {
            tsv.push('\n');
        }
        let complete = row.len() == columns;
        let mut current = 0;
        for (i, cell) in row.into_iter().enumerate() {
            let column = if complete {
                i
            } else {
                separators.partition_point(|x| *x < (cell.left + cell.right) / 2)
            };
            if i != 0 && current == column {
                tsv.push(' ');
            }
            tsv.extend(std::iter::repeat_n('\t', column - current));
            tsv.push_str(&cell.value);
            current = column;
        }
        tsv.extend(std::iter::repeat_n('\t', columns - 1 - current));
    }
    tsv
}

fn display_payload(bytes: Vec<u8>) -> String {
    if let Ok(s) = std::str::from_utf8(&bytes)
        && !s.contains('\0')
    {
        return s.to_owned();
    }
    let mut hex = String::from("Binary (hex):");
    for b in bytes {
        let _ = write!(hex, " {b:02X}");
    }
    hex
}

fn decode(grey: GrayImage) -> Vec<String> {
    let mut prepared = rqrr::PreparedImage::prepare(grey);
    let mut grids = prepared.detect_grids();
    grids.sort_by_key(|g| (g.bounds[0].y, g.bounds[0].x));
    grids
        .into_iter()
        .filter_map(|grid| {
            let mut bytes = Vec::new();
            grid.decode_to(&mut bytes).ok()?;
            Some(display_payload(bytes))
        })
        .collect()
}

pub fn qr(image: &RgbaImage) -> Vec<String> {
    if image.width().min(image.height()) < 21 {
        return Vec::new();
    }
    let mut grey = imageops::grayscale(image);
    let samples = grey.as_raw().iter().step_by((grey.len() / 4096).max(1));
    let dark = samples.clone().filter(|&&v| v < 110).count() > samples.count() / 2;
    if !dark {
        return decode(grey);
    }
    let found = decode(grey.clone());
    if !found.is_empty() {
        return found;
    }
    imageops::invert(&mut grey);
    decode(grey)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::PixelRect;
    use image::{DynamicImage, Luma, Rgba};

    fn word(text: &str, x: u32, y: u32) -> Word {
        Word {
            text: text.to_owned(),
            rect: PixelRect {
                left: x,
                top: y,
                right: x + text.chars().count() as u32 * 7,
                bottom: y + 14,
            },
        }
    }

    #[test]
    fn groups_by_geometry_not_ocr_order_and_keeps_blank_columns() {
        let words = [
            word("Price", 240, 9),
            word("Item", 10, 10),
            word("Count", 140, 12),
            word("3", 148, 38),
            word("Blue", 10, 37),
            word("£10.50", 233, 36),
            word("pen", 43, 38),
            word("$1", 261, 60),
            word("Ink", 10, 62),
            word("2", 148, 80),
            word("Tip", 10, 102),
        ];
        assert_eq!(
            table(&words),
            "Item\tCount\tPrice\nBlue pen\t3\t£10.50\nInk\t\t$1\n\t2\t\nTip\t\t"
        );
    }

    #[test]
    fn ordinary_spaces_and_empty_inputs_do_not_create_extra_cells() {
        assert_eq!(table(&[]), "");
        assert_eq!(
            table(&[word("Hello", 0, 1), word("world", 39, 2)]),
            "Hello world"
        );
    }

    #[test]
    fn decodes_real_qr_pixels_without_treating_payloads_as_links() {
        let payload = "https://example.org/?n=42&kind=test";
        let qr = qrcode::QrCode::new(payload)
            .unwrap()
            .render::<Luma<u8>>()
            .module_dimensions(6, 6)
            .build();
        let mut image = DynamicImage::ImageLuma8(qr).into_rgba8();
        assert_eq!(super::qr(&image), [payload]);
        imageops::invert(&mut image);
        assert_eq!(super::qr(&image), [payload]);
        assert!(super::qr(&RgbaImage::from_pixel(64, 64, Rgba([255; 4]))).is_empty());
    }

    #[test]
    fn binary_payload_is_not_silently_truncated_at_nul() {
        let qr = qrcode::QrCode::new([1, 0, 255, 65])
            .unwrap()
            .render::<Luma<u8>>()
            .build();
        assert_eq!(
            super::qr(&DynamicImage::ImageLuma8(qr).into_rgba8()),
            ["Binary (hex): 01 00 FF 41"]
        );
    }
}
