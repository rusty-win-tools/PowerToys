use super::*;
use crate::workspace;
use image::{Frame, ImageEncoder, Rgb, Rgba, codecs::gif::GifEncoder};
use std::fs;

#[test]
fn each_output_is_a_real_decodable_copy_with_expected_alpha() -> Result<()> {
    let root = workspace();
    let path = root.path().join("Crème 旅.png");
    let rgba = RgbaImage::from_pixel(80, 40, Rgba([220, 20, 90, 128]));
    rgba.save(&path)?;
    let original = fs::read(&path)?;
    let folder = root.path().join("Exports");
    fs::create_dir(&folder)?;
    let occupied = folder.join("Crème 旅 - converted.png");
    fs::write(&occupied, b"existing")?;
    let progress = Progress::default();
    for (format, expected) in [
        (Format::Png, ImageFormat::Png),
        (Format::Jpeg, ImageFormat::Jpeg),
        (Format::Bmp, ImageFormat::Bmp),
        (Format::Tiff, ImageFormat::Tiff),
        (Format::WebP, ImageFormat::WebP),
    ] {
        let plan = Plan {
            settings: Settings {
                format,
                black: format == Format::Bmp,
                ..Settings::default()
            },
            folder: Some(folder.clone()),
        };
        let output = convert(&path, &plan, &progress)?;
        assert_eq!(output.path.parent(), Some(folder.as_path()));
        let data = fs::read(&output.path)?;
        assert_eq!(output.bytes, data.len() as u64);
        assert_eq!(image::guess_format(&data)?, expected);
        let decoded = load(&output.path, &progress)?.image;
        assert_eq!(decoded.dimensions(), (80, 40));
        let pixel = decoded.get_pixel(12, 2);
        match format {
            Format::Bmp => assert_eq!(pixel.0, [110, 10, 45, 255]),
            Format::Jpeg => {
                assert_eq!(pixel[3], 255);
                assert!(pixel[0].abs_diff(237) <= 4 && pixel[1].abs_diff(137) <= 4);
            }
            _ => assert_eq!(pixel, rgba[(12, 2)]),
        }
    }
    assert_eq!(fs::read(&path)?, original);
    assert_eq!(fs::read(occupied)?, b"existing");
    assert_eq!(fs::read_dir(folder)?.count(), 6);
    Ok(())
}

#[test]
fn exif_orientation_precedes_fit_and_is_not_applied_twice() -> Result<()> {
    let root = workspace();
    let path = root.path().join("turn.jpg");
    let pixels = RgbImage::from_fn(80, 40, |x, _| {
        if x < 40 {
            Rgb([255, 0, 0])
        } else {
            Rgb([0, 0, 255])
        }
    });
    let mut encoder = JpegEncoder::new_with_quality(File::create_new(&path)?, 95);
    encoder.set_exif_metadata(
        b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec(),
    )?;
    encoder.encode_image(&pixels)?;
    drop(encoder);
    let progress = Progress::default();
    let preview = inspect(&path, &progress)?;
    assert_eq!(preview.dimensions, (40, 80));
    assert!(preview.pixels.unwrap()[(20, 5)].r() > 230);
    let mut plan = Plan::default();
    plan.settings.size = Size::Box;
    plan.settings.width = 35;
    plan.settings.height = 50;
    let output = convert(&path, &plan, &progress)?;
    let result = load(&output.path, &progress)?;
    assert_eq!(result.image.dimensions(), (25, 50));
    assert!(!result.oriented);
    assert!(result.image.get_pixel(8, 42)[2] > 230);
    plan.settings.size = Size::Edge;
    plan.settings.width = 900;
    let again = convert(&path, &plan, &progress)?;
    assert_eq!(image::image_dimensions(again.path)?, (40, 80));
    Ok(())
}

#[test]
fn resampling_does_not_bleed_hidden_color_and_jpeg_quality_changes_output() -> Result<()> {
    let root = workspace();
    let path = root.path().join("edge.png");
    RgbaImage::from_fn(2, 1, |x, _| {
        if x == 0 {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([0, 0, 255, 0])
        }
    })
    .save(&path)?;
    let progress = Progress::default();
    let mut plan = Plan::default();
    plan.settings.size = Size::Edge;
    plan.settings.width = 1;
    let result = convert(&path, &plan, &progress)?;
    let pixel = image::open(result.path)?.get_pixel(0, 0);
    assert!(pixel[0] > 245 && pixel[2] < 5 && pixel[3].abs_diff(128) <= 1);
    let texture = root.path().join("texture.bmp");
    RgbImage::from_fn(160, 90, |x, y| {
        Rgb([(x * 13) as u8, (y * 17) as u8, (x * y) as u8])
    })
    .save(&texture)?;
    plan.settings.size = Size::Original;
    plan.settings.format = Format::Jpeg;
    plan.settings.quality = 25;
    let small = convert(&texture, &plan, &progress)?;
    plan.settings.quality = 96;
    let detailed = convert(&texture, &plan, &progress)?;
    assert!(small.bytes < detailed.bytes);
    Ok(())
}

#[test]
fn rejects_oversized_or_damaged_inputs_and_removes_canceled_staging() -> Result<()> {
    let root = workspace();
    let bitmap = root.path().join("large.bmp");
    RgbImage::new(1, 1).save(&bitmap)?;
    let mut header = fs::read(&bitmap)?;
    header[18..22].copy_from_slice(&10_000u32.to_le_bytes());
    header[22..26].copy_from_slice(&10_000u32.to_le_bytes());
    fs::write(&bitmap, &header)?;
    let plan = Plan::default();
    let progress = Progress::default();
    let error = convert(&bitmap, &plan, &progress).unwrap_err();
    assert!(format!("{error:#}").contains("48 megapixels"));
    let broken = root.path().join("bad.jpg");
    fs::write(&broken, b"not a JPEG")?;
    assert!(convert(&broken, &plan, &progress).is_err());
    let staged = plan.stage(&broken)?.into_temp_path();
    fs::write(&staged, b"partial")?;
    progress.cancel();
    assert!(publish(staged, &broken, String::new(), &progress).is_err());
    assert_eq!(fs::read_dir(root.path())?.count(), 2);
    assert_eq!(fs::read(bitmap)?, header);
    Ok(())
}

#[test]
fn rejects_animated_or_multi_page_files_without_silently_truncating() -> Result<()> {
    let root = workspace();
    let path = root.path().join("still.gif");
    let pixels = RgbaImage::from_pixel(4, 2, Rgba([100, 20, 215, 255]));
    pixels.save(&path)?;
    let progress = Progress::default();
    assert_eq!(inspect(&path, &progress)?.dimensions, (4, 2));
    let animated = root.path().join("two.gif");
    let mut gif = GifEncoder::new(File::create_new(&animated)?);
    gif.encode_frame(Frame::new(pixels.clone()))?;
    gif.encode_frame(Frame::new(pixels))?;
    drop(gif);
    let tiff = root.path().join("two.tif");
    let mut pages = tiff::encoder::TiffEncoder::new(File::create_new(&tiff)?)?;
    for value in [0, 255] {
        pages.write_image::<tiff::encoder::colortype::Gray8>(1, 1, &[value])?;
    }
    drop(pages);
    for input in [&animated, &tiff] {
        assert!(convert(input, &Plan::default(), &progress).is_err());
    }
    assert_eq!(fs::read_dir(root.path())?.count(), 3);
    Ok(())
}

#[test]
fn normalizes_tiff_associated_alpha_for_other_readers() -> Result<()> {
    let root = workspace();
    let input = root.path().join("premultiplied.tif");
    let mut tiff = tiff::encoder::TiffEncoder::new(File::create_new(&input)?)?;
    let mut page = tiff.new_image::<tiff::encoder::colortype::RGB8>(1, 1)?;
    page.extra_samples(&[ExtraSamples::AssociatedAlpha])?;
    page.write_data(&[128, 64, 0, 128])?;
    drop(tiff);
    let mut plan = Plan::default();
    plan.settings.format = Format::Tiff;
    let output = convert(&input, &plan, &Progress::default())?;
    let mut result = tiff::decoder::Decoder::new(File::open(&output.path)?)?;
    assert_eq!(result.get_tag_u16_vec(Tag::ExtraSamples)?, vec![2]);
    assert_eq!(
        image::open(output.path)?.get_pixel(0, 0).0,
        [255, 128, 0, 128]
    );
    Ok(())
}
