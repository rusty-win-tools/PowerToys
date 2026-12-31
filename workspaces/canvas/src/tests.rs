use crate::{
    document::{Annotation, Area, Document, Transform},
    pixels::{self, Mark, Shape},
    product::{self, Progress, Shot, Size, Source, Style},
    worker::{FileType, encode},
};
use image::{Rgba, RgbaImage};
use pulse_ui::egui::{Rect, pos2};
use std::{fs, io::Cursor, sync::Arc};

#[test]
fn reversed_fractional_crop_rotation_and_history_preserve_pixels() {
    let src = RgbaImage::from_fn(5, 4, |x, y| Rgba([x as u8, y as u8, 128, 90]));
    let mut doc = Document::new(src.clone(), "snap".into(), true);
    assert!(
        Area::clipped(
            Rect::from_two_pos(pos2(2.5, 1.), pos2(2.5, 3.)),
            src.dimensions()
        )
        .is_none()
    );
    let area = Area::clipped(
        Rect::from_two_pos(pos2(8., 2.8), pos2(1.2, 1.1)),
        src.dimensions(),
    )
    .unwrap();
    doc.transform(Transform::Crop(area), 8192).unwrap();
    doc.transform(Transform::Right, 8192).unwrap();
    assert_eq!(doc.image.dimensions(), (2, 4));
    assert_eq!(doc.image[(0, 0)], src[(1, 2)]);
    assert_eq!(doc.image[(1, 3)], src[(4, 1)]);
    doc.saved("cropped.png".into());
    doc.undo().unwrap();
    assert!(doc.status().dirty);
    doc.redo().unwrap();
    assert!(!doc.status().dirty);
    doc.undo().unwrap();
    doc.undo().unwrap();
    assert_eq!(doc.image, src);
    doc.transform(Transform::Left, 8192).unwrap();
    assert!(!doc.status().redo);
    assert!(doc.status().dirty);
}

#[test]
fn resize_filters_alpha_and_rejects_invalid_edits_without_losing_work() {
    let mut src = RgbaImage::from_pixel(2, 1, Rgba([255, 0, 0, 255]));
    src[(1, 0)] = Rgba([0, 255, 0, 0]);
    let mut doc = Document::new(src.clone(), "alpha".into(), true);
    doc.transform(Transform::Resize(3, 1), 8192).unwrap();
    let mid = doc.image[(1, 0)];
    assert_eq!(mid[0], 255);
    assert_eq!(mid[1], 0);
    assert!((127..=128).contains(&mid[3]));
    assert!(doc.transform(Transform::Resize(0, 8), 8192).is_err());
    assert!(doc.transform(Transform::Resize(8192, 8192), 8192).is_err());
    assert_eq!(doc.image.dimensions(), (3, 1));
    doc.undo().unwrap();
    assert_eq!(doc.image, src);
}

#[test]
fn preview_undo_and_png_export_share_clipped_ink_and_text_pixels() {
    let empty = RgbaImage::from_pixel(160, 90, Rgba([5, 6, 7, 0]));
    let mut doc = Document::new(empty.clone(), "blank".into(), true);
    let mut annotations = vec![Annotation::Label {
        at: pos2(83., 62.),
        height: 32.,
        rgb: [0, 36, 255],
        text: "Review".into(),
    }];
    for shape in [Shape::Arrow, Shape::Box, Shape::Pen] {
        let mut mark = Mark::new(shape, 4., [255, 48, 60], pos2(0., 0.));
        mark.extend(pos2(110., 48.));
        annotations.push(Annotation::Ink(mark));
    }
    for annotation in &annotations {
        let before = doc.image.clone();
        let preview = doc.preview(annotation).unwrap();
        assert_eq!(doc.image, before);
        let update = doc.paint(annotation).unwrap();
        assert_eq!(preview.area, update.area);
        assert_eq!(preview.image, update.image);
        let area = update.area.unwrap();
        let actual =
            image::imageops::crop_imm(&doc.image, area.x, area.y, area.w, area.h).to_image();
        assert_eq!(pixels::texture(&actual), preview.image);
    }
    assert!(doc.image[(0, 0)][3] > 0);
    assert!(doc.image[(110, 0)][3] > 0);
    assert!(doc.image.pixels().any(|p| p[2] == 255 && p[3] > 0));
    let mut bytes = Vec::new();
    encode(&mut bytes, &doc.image, FileType::Png).unwrap();
    assert_eq!(pixels::decode(Cursor::new(bytes), 8192).unwrap(), doc.image);
    for _ in annotations {
        doc.undo().unwrap();
    }
    assert_eq!(doc.image, empty);
}

#[test]
fn jpeg_composites_transparent_pixels_on_white() {
    let src = RgbaImage::from_pixel(16, 8, Rgba([207, 0, 50, 0]));
    let mut bytes = Vec::new();
    encode(&mut bytes, &src, FileType::Jpeg).unwrap();
    let decoded = pixels::decode(Cursor::new(bytes), 8192).unwrap();
    assert_eq!(decoded.dimensions(), src.dimensions());
    assert!(decoded.pixels().all(|p| p.0.iter().all(|&v| v >= 253)));
}

#[test]
fn zoomed_pointer_gesture_is_committed_in_source_coordinates() {
    use crate::{
        Action,
        document::Update,
        view::{Surface, Tools},
        worker::Job,
    };
    use pulse_ui::egui::{
        CentralPanel, Context, Event, Frame, Modifiers, PointerButton, Pos2, RawInput, vec2,
    };

    let ctx = Context::default();
    let mut surface = Surface::default();
    let mut tools = Tools::default();
    surface.update(
        &ctx,
        Update {
            area: None,
            image: pixels::texture(&RgbaImage::new(100, 80)),
        },
    );
    surface.camera.actual();
    surface.camera.zoom_by(2., vec2(20., -8.));
    let mut run = |events| {
        let mut action = None;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300., 240.))),
            events,
            ..RawInput::default()
        };
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                action = surface.show(
                    ui,
                    pulse_ui::Palette::new(false, "Canvas"),
                    &mut tools,
                    true,
                );
            });
        });
        action
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let (start, end) = (pos2(50., 68.), pos2(130., 108.));
    run(vec![Event::PointerMoved(start)]);
    let preview = run(vec![button(start, true)]);
    assert!(matches!(preview, Some(Action::Job(Job::Preview(Some(_))))));
    let action = run(vec![Event::PointerMoved(end), button(end, false)]);
    let Some(Action::Job(Job::Paint(Annotation::Ink(mark)))) = action else {
        panic!("the pointer drag didn't commit ink");
    };
    assert_eq!(mark.points, [[10., 10.], [50., 30.]]);
}

#[test]
fn trim_handles_transparent_mattes_and_keeps_ambiguous_or_empty_scans_whole() {
    let mut image = RgbaImage::from_fn(80, 60, |x, y| Rgba([x as u8, 20, y as u8, 0]));
    let all = Area {
        x: 0,
        y: 0,
        w: 80,
        h: 60,
    };
    assert_eq!(product::trim(&image, 0), all);
    image[(5, 12)] = Rgba([0, 10, 20, 255]);
    image[(70, 52)] = Rgba([5, 10, 20, 255]);
    assert_eq!(
        product::trim(&image, 0),
        Area {
            x: 5,
            y: 12,
            w: 66,
            h: 41
        }
    );
    image[(79, 0)] = Rgba([40, 45, 55, 255]);
    assert_eq!(product::trim(&image, 0), all);
}

fn branded() -> Style {
    Style {
        size: Size::Link,
        padding: 50,
        gradient: false,
        shadow: false,
        brand: "Copper Kite".into(),
        ..Style::default()
    }
}

#[test]
fn drag_maps_back_through_trim_and_hides_source_pixels_before_resampling() -> anyhow::Result<()> {
    let screen = |secret| {
        RgbaImage::from_fn(1280, 960, |x, y| {
            if (480..800).contains(&x) && (420..540).contains(&y) {
                secret
            } else if (40..1240).contains(&x) && (80..880).contains(&y) {
                Rgba([36, 85, 129, 255])
            } else {
                Rgba([250, 250, 250, 255])
            }
        })
    };
    let first = Arc::new(screen(Rgba([230, 50, 20, 255])));
    let mut shot = Shot::new(Source::Editor("edit".into(), first.clone()));
    let style = branded();
    let before = product::render(&shot, &style)?;
    assert_eq!(before.image.dimensions(), (1200, 630));
    let layout = before.layout;
    assert_eq!(
        layout.crop,
        Area {
            x: 40,
            y: 80,
            w: 1200,
            h: 800
        }
    );
    let area = layout.picture;
    assert!((area.w as f32 / area.h as f32 - 1.5).abs() < 0.005);
    assert!(
        layout
            .mask(Rect::from_two_pos(pos2(0., 0.), pos2(10., 10.)))
            .is_none()
    );
    let point = |x, y| {
        pos2(
            area.x as f32 + area.w as f32 * x,
            area.y as f32 + area.h as f32 * y,
        )
    };
    let mask = layout
        .mask(Rect::from_two_pos(point(0.75, 0.75), point(0.25, 0.25)))
        .unwrap();
    assert_eq!(
        mask,
        Area {
            x: 340,
            y: 280,
            w: 600,
            h: 400
        }
    );
    shot.masks.push(mask);
    let redacted = product::render(&shot, &style)?;
    shot.source = Source::Editor("second".into(), Arc::new(screen(Rgba([0, 220, 1, 255]))));
    let other = product::render(&shot, &style)?;
    assert_eq!(other.image, redacted.image);
    assert_ne!(before.image[(600, 330)], redacted.image[(600, 330)]);
    assert_eq!(first[(640, 480)], Rgba([230, 50, 20, 255]));
    assert_eq!(&redacted.image[(0, 0)].0[..3], &style.background);
    assert_eq!(&redacted.image[(600, 50)].0[..3], &style.accent);
    assert!(
        redacted
            .image
            .rows()
            .take(area.y as usize)
            .flatten()
            .any(|px| px[0] > 230 && px[1] > 230 && px[2] > 230)
    );
    assert!(redacted.image.pixels().all(|px| px[3] == 255));
    Ok(())
}

#[test]
fn batch_exports_only_approved_proofs_without_clobbering_even_a_later_target() -> anyhow::Result<()>
{
    use crate::studio::{Event, Task};
    let dir = tempfile::tempdir_in(std::env::current_dir()?)?;
    let root = dir.path();
    let folder = root.join("publish");
    fs::create_dir(&folder)?;
    let style_file = root.join("saved-style.json");
    branded().save(&style_file)?;
    let style = Style::load(&style_file)?.unwrap();
    let paths = [root.join("input.png"), root.join("Shot-002.png")];
    for (i, path) in paths.iter().enumerate() {
        RgbaImage::from_pixel(80, 60, Rgba([12, 120, i as u8 * 170, 255])).save(path)?;
    }
    let mut shots = paths
        .each_ref()
        .map(|path| Shot::new(Source::File(path.clone())));
    let originals = paths.each_ref().map(|path| fs::read(path).unwrap());
    let mut previews = Vec::new();
    for shot in &mut shots {
        shot.masks.push(Area {
            x: 1,
            y: 2,
            w: 19,
            h: 10,
        });
        let Event::Preview(_, result) =
            Task::Render(1, shot.clone(), style.clone()).run(None, 8192)?
        else {
            panic!("expected preview");
        };
        let (preview, _, proof) = result?;
        shot.original = Some(proof.original);
        shot.approval = Some(proof);
        previews.push(preview);
    }
    let progress = Progress::default();
    assert!(product::publish(&shots, &style, root, &progress).is_err());
    assert!(!root.join("Shot-001.png").exists());
    let mut unreviewed = shots.clone();
    unreviewed[1].approval = None;
    assert!(product::publish(&unreviewed, &style, &folder, &progress).is_err());
    assert_eq!(fs::read_dir(&folder)?.count(), 0);
    let results = product::publish(&shots, &style, &folder, &progress)?;
    assert_eq!(results.done, 2);
    for i in 0..2 {
        let output = image::open(folder.join(product::output_name(i)))?.into_rgba8();
        assert_eq!(pixels::texture(&output), previews[i]);
        assert_eq!(fs::read(&paths[i])?, originals[i]);
    }
    Ok(())
}

#[test]
fn changed_pixels_or_redactions_require_a_new_review_before_writing() -> anyhow::Result<()> {
    let dir = tempfile::tempdir_in(std::env::current_dir()?)?;
    let file = dir.path().join("input.png");
    let mut image = RgbaImage::from_pixel(40, 20, Rgba([15, 16, 17, 255]));
    image.save(&file)?;
    let mut shot = Shot::new(Source::File(file.clone()));
    let style = branded();
    let proof = product::render(&shot, &style)?.proof;
    shot.original = Some(proof.original);
    shot.approval = Some(proof);
    let progress = Progress::default();
    shot.masks.push(Area {
        x: 5,
        y: 2,
        w: 10,
        h: 10,
    });
    let result = product::publish(&[shot.clone()], &style, dir.path(), &progress)?;
    assert_eq!(result.done, 0);
    assert_eq!(result.errors.len(), 1);
    shot.approval = Some(product::render(&shot, &style)?.proof);
    image[(7, 8)] = Rgba([0, 0, 250, 255]);
    image.save(&file)?;
    let result = product::publish(&[shot], &style, dir.path(), &progress)?;
    assert_eq!(result.done, 0);
    assert_eq!(result.errors.len(), 1);
    assert!(!dir.path().join(product::output_name(0)).exists());
    Ok(())
}
