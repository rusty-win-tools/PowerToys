use super::{
    clock::Clock,
    history,
    plan::{self, Format, Group, Rule, Step},
    win,
};
use anyhow::Result;
use std::{fs, path::Path};
use tempfile::TempDir;

fn workspace() -> Result<TempDir> {
    Ok(TempDir::new_in(std::env::current_dir()?)?)
}

fn go(_: usize, _: usize, _: &Path) -> bool {
    true
}

#[test]
fn ordered_rename_move_and_persistent_undo() -> Result<()> {
    let dir = workspace()?;
    let root = dir.path();
    let log = root.join("history");
    fs::write(root.join("z.txt"), "second")?;
    fs::write(root.join("a.txt"), "first")?;
    let files = plan::add_paths(vec![], vec![root.into(), root.join("a.txt")])?;
    let steps: Vec<Step> = vec![
        Rule::Affix {
            prefix: "raw-".into(),
            suffix: "".into(),
        }
        .into(),
        Rule::Replace {
            find: "raw".into(),
            with: "post".into(),
        }
        .into(),
        Rule::Number {
            start: 7,
            digits: 2,
            append: true,
        }
        .into(),
        Rule::Organize(Group::Kind).into(),
    ];
    let rows = plan::preview(&files, &steps);
    assert_eq!(rows[0].relative(), r"Documents\post-a-07.txt", "{rows:#?}");
    assert_eq!(history::apply(&log, &rows, &steps, go)?.done, 2);
    drop(rows);
    assert_eq!(
        fs::read_to_string(root.join(r"Documents\post-z-08.txt"))?,
        "second"
    );
    assert!(!root.join("a.txt").exists());
    let runs = history::list(&log)?;
    assert_eq!(history::undo(&runs[0], false, go)?.done, 2);
    assert_eq!(fs::read_to_string(root.join("a.txt"))?, "first");
    assert!(history::list(&log)?.is_empty());
    Ok(())
}

#[test]
fn resize_and_convert_write_an_independent_copy() -> Result<()> {
    let dir = workspace()?;
    let src = dir.path().join("photo.png");
    let log = dir.path().join("history");
    image::RgbImage::from_pixel(120, 60, image::Rgb([30, 140, 200])).save(&src)?;
    let original = fs::read(&src)?;
    let steps = [
        Rule::Resize {
            width: 40,
            height: 40,
            fit: true,
        }
        .into(),
        Rule::Convert(Format::Jpeg).into(),
        Rule::Organize(Group::Extension).into(),
    ];
    let rows = plan::preview(std::slice::from_ref(&src), &steps);
    assert_eq!(rows[0].relative(), r"jpg\photo.jpg");
    let report = history::apply(&log, &rows, &steps, go)?;
    assert_eq!(report.done, 1, "{report:?}");
    let result = &rows[0].target;
    assert_eq!(
        image::guess_format(&fs::read(result)?)?,
        image::ImageFormat::Jpeg
    );
    assert_eq!(image::image_dimensions(result)?, (40, 20));
    assert_eq!(fs::read(&src)?, original);
    let report = history::undo(&history::list(&log)?[0], false, go)?;
    assert_eq!(report.done, 1, "{report:?}");
    assert!(!result.exists());
    assert_eq!(fs::read(src)?, original);
    Ok(())
}

#[test]
fn resize_only_respects_conflicts_and_undo_checks_bytes_not_just_metadata() -> Result<()> {
    let dir = workspace()?;
    let src = dir.path().join("source.png");
    let log = dir.path().join("history");
    image::RgbImage::new(32, 16).save(&src)?;
    let files = [src.clone()];
    let steps = [Rule::Resize {
        width: 16,
        height: 16,
        fit: false,
    }
    .into()];
    let rows = plan::preview(&files, &steps);
    let output = &rows[0].target;
    assert_ne!(output, &src);
    assert_eq!(history::apply(&log, &rows, &steps, go)?.done, 1);
    assert_eq!(image::image_dimensions(output)?, (16, 16));
    assert!(plan::preview(&files, &steps)[0].issue.is_some());
    let time = fs::metadata(&src)?.modified()?;
    let mut bytes = fs::read(&src)?;
    bytes[0] ^= 1;
    fs::write(&src, bytes)?;
    fs::File::options()
        .write(true)
        .open(&src)?
        .set_modified(time)?;
    let run = history::list(&log)?.remove(0);
    let report = history::undo(&run, false, go)?;
    assert_eq!(report.done, 0);
    assert!(output.exists());
    Ok(())
}

#[test]
fn preview_blocks_cycles_invalid_names_and_duplicate_targets() -> Result<()> {
    let dir = workspace()?;
    let files = [dir.path().join("2.txt"), dir.path().join("1.txt")];
    for file in &files {
        fs::write(file, "untouched")?;
    }
    let steps = [Rule::Number {
        start: 1,
        digits: 1,
        append: false,
    }
    .into()];
    let rows = plan::preview(&files, &steps);
    assert!(
        rows.iter()
            .all(|r| r.issue.as_ref().is_some_and(|i| i.contains("cycles")))
    );
    assert!(history::apply(&dir.path().join("history"), &rows, &steps, go).is_err());
    let steps = [Rule::Replace {
        find: "2".into(),
        with: "1".into(),
    }
    .into()];
    assert!(
        plan::preview(&files, &steps)
            .iter()
            .all(|r| r.issue.is_some())
    );
    for name in [
        "",
        "..",
        "CON.txt",
        "cOm1",
        "NUL .txt",
        "LPT².txt",
        "a?",
        "a:",
        "x.",
        "x ",
        r"..\a",
        "/b",
    ] {
        assert!(win::check_name(name).is_err(), "{name}");
    }
    let steps = [Rule::Organize(Group::Folder(r"..\other".into())).into()];
    assert!(
        plan::preview(&files, &steps)
            .iter()
            .all(|r| r.issue.is_some())
    );
    Ok(())
}

#[test]
fn changed_or_occupied_files_survive_even_after_preview_and_restart() -> Result<()> {
    let dir = workspace()?;
    let log = dir.path().join("history");
    let src = dir.path().join("a.txt");
    let dst = dir.path().join("b.txt");
    fs::write(&src, "original")?;
    let steps = [Rule::Replace {
        find: "a".into(),
        with: "b".into(),
    }
    .into()];
    let rows = plan::preview(std::slice::from_ref(&src), &steps);
    let report = history::apply(&log, &rows, &steps, |_, _, _| {
        fs::write(&dst, "late arrival").unwrap();
        true
    })?;
    assert_eq!(report.done, 0);
    assert_eq!(fs::read_to_string(&dst)?, "late arrival");
    assert_eq!(fs::read_to_string(&src)?, "original");
    fs::remove_file(&dst)?;
    assert_eq!(history::apply(&log, &rows, &steps, go)?.done, 1);
    fs::write(&src, "another file")?;
    let run = history::list(&log)?.remove(0);
    assert_eq!(history::undo(&run, false, go)?.done, 0);
    assert_eq!(fs::read_to_string(&src)?, "another file");
    fs::remove_file(&src)?;
    fs::write(&dst, "edited contents")?;
    assert_eq!(history::undo(&run, false, go)?.done, 0);
    assert_eq!(fs::read_to_string(&dst)?, "edited contents");
    assert_eq!(history::undo(&run, true, go)?.done, 1);
    assert!(dst.exists());
    Ok(())
}

#[test]
fn case_only_renames_are_reversible_and_cancel_is_per_file() -> Result<()> {
    let dir = workspace()?;
    let log = dir.path().join("history");
    let paths = [dir.path().join("first.txt"), dir.path().join("second.txt")];
    for file in &paths {
        fs::write(file, "text")?;
    }
    let steps = [Rule::Case { upper: true }.into()];
    let rows = plan::preview(&paths, &steps);
    let report = history::apply(&log, &rows, &steps, |n, _, _| n == 0)?;
    assert!(report.stopped);
    assert_eq!(report.done, 1, "{report:?}");
    let names = || {
        fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect::<Vec<_>>()
    };
    assert!(names().iter().any(|n| n == "FIRST.txt"));
    assert!(names().iter().any(|n| n == "second.txt"));
    assert_eq!(history::undo(&history::list(&log)?[0], false, go)?.done, 1);
    assert!(names().iter().any(|n| n == "first.txt"));
    Ok(())
}

fn jpeg() -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(12, 10, image::Rgb([50, 120, 76]))
        .write_to(&mut out, image::ImageFormat::Jpeg)?;
    Ok(out.into_inner())
}

// A primary IFD, ExifIFD, three distinct dates, time-zone and subsecond data.
fn photo(little: bool) -> Result<Vec<u8>> {
    let short = |n: u16| {
        if little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    };
    let long = |n: u32| {
        if little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    };
    let mut data = Vec::new();
    data.extend(if little { b"II" } else { b"MM" });
    data.extend(short(42));
    data.extend(long(8));
    let record = |data: &mut Vec<u8>, tag, ty, count, value: [u8; 4]| {
        data.extend(short(tag));
        data.extend(short(ty));
        data.extend(long(count));
        data.extend(value);
    };
    data.extend(short(2));
    record(&mut data, 0x0132, 2, 20, long(92));
    record(&mut data, 0x8769, 4, 1, long(38));
    data.extend(long(0));
    data.extend(short(4));
    record(&mut data, 0x9003, 2, 20, long(112));
    record(&mut data, 0x9004, 2, 20, long(132));
    record(&mut data, 0x9011, 2, 7, long(152));
    record(&mut data, 0x9291, 2, 4, *b"425\0");
    data.extend(long(0));
    data.extend(b"2024:03:01 01:00:00\0");
    data.extend(b"2024:03:01 00:00:30\0");
    data.extend(b"2024:03:01 00:01:31\0");
    data.extend(b"+05:30\0");
    let mut result = vec![0xff, 0xd8, 0xff, 0xe1];
    result.extend(((data.len() + 8) as u16).to_be_bytes());
    result.extend(b"Exif\0\0");
    result.extend(data);
    result.extend(b"\xff\xfe\0\x152024:03:01 00:00:30");
    result.extend(&jpeg()?[2..]);
    Ok(result)
}

#[test]
fn time_pair_shifts_real_jpeg_copies_across_leap_day_and_undo_survives_reload() -> Result<()> {
    let dir = workspace()?;
    let log = dir.path().join("history");
    let paths = ["one.jpg", "two.JPEG", "no-exif.jpg", "note.txt"].map(|n| dir.path().join(n));
    let originals = [
        photo(true)?,
        photo(false)?,
        jpeg()?,
        b"preserve me".to_vec(),
    ];
    for (path, bytes) in paths.iter().zip(&originals) {
        fs::write(path, bytes)?;
    }
    let clock = Clock {
        pair: true,
        recorded: "2024-03-01 00:00:30".into(),
        actual: "2024-02-29 23:59:00".into(),
        ..Default::default()
    };
    let steps = [
        Rule::Clock(clock).into(),
        Rule::Organize(Group::Folder("Corrected".into())).into(),
    ];
    let rows = plan::preview(&paths, &steps);
    for row in &rows[..2] {
        let edit = row.clock.as_ref().expect("expected EXIF preview");
        assert_eq!(edit.capture().before, "2024-03-01 00:00:30");
        assert_eq!(edit.capture().after, "2024-02-29 23:59:00");
        assert_eq!(edit.changes.len(), 3);
    }
    assert!(
        rows[2..]
            .iter()
            .all(|row| !row.changed() && row.skipped.is_some())
    );
    let report = history::apply(&log, &rows, &steps, go)?;
    assert_eq!(report.done, 2, "{report:?}");
    for i in 0..2 {
        let mut expected = originals[i].clone();
        for (position, date) in [
            (92, b"2024:03:01 00:58:30"),
            (112, b"2024:02:29 23:59:00"),
            (132, b"2024:03:01 00:00:01"),
        ] {
            expected[12 + position..12 + position + 19].copy_from_slice(date);
        }
        assert_eq!(fs::read(&rows[i].target)?, expected);
        assert_eq!(
            image::open(&rows[i].target)?.to_rgb8(),
            image::open(&paths[i])?.to_rgb8()
        );
    }
    let run = history::list(&log)?.remove(0);
    assert_eq!(history::undo(&run, false, go)?.done, 2);
    assert!(rows[..2].iter().all(|r| !r.target.exists()));
    for (path, bytes) in paths.iter().zip(originals) {
        assert_eq!(fs::read(path)?, bytes);
    }
    Ok(())
}

#[test]
fn unsafe_exif_never_falls_back_to_a_rename_or_partial_clock_change() -> Result<()> {
    let dir = workspace()?;
    let source = dir.path().join("original.jpg");
    let steps = [
        Rule::Case { upper: true }.into(),
        Rule::Clock(Clock {
            hours: 3,
            ..Default::default()
        })
        .into(),
    ];
    let original = photo(true)?;
    let cases: &[(usize, &[u8])] = &[
        (30, &8u32.to_le_bytes()),      // cyclic directory
        (40, &0x9005u16.to_le_bytes()), // no capture tag
        (42, &4u16.to_le_bytes()),      // not ASCII
        (44, &19u32.to_le_bytes()),     // unsafe field length
        (48, &u32::MAX.to_le_bytes()),  // out of bounds
        (48, &92u32.to_le_bytes()),     // aliased dates
        (52, &0x9003u16.to_le_bytes()), // duplicate capture tag
        (72, &112u32.to_le_bytes()),    // time-zone payload aliases capture
        (92, b"9999:12:31 23:59:59"),   // one of three dates would overflow
        (132, b"2023:02:29 18:16:45"),  // invalid related date
        (151, b"X"),                    // missing terminator
    ];
    for &(position, replacement) in cases {
        let mut malformed = original.clone();
        malformed[12 + position..12 + position + replacement.len()].copy_from_slice(replacement);
        fs::write(&source, &malformed)?;
        let rows = plan::preview(std::slice::from_ref(&source), &steps);
        assert!(
            rows[0].skipped.is_some(),
            "not skipped at {position}: {rows:?}"
        );
        assert_eq!(rows[0].target, source);
        assert!(history::apply(&dir.path().join("history"), &rows, &steps, go).is_err());
        assert_eq!(fs::read(&source)?, malformed);
    }
    Ok(())
}

#[test]
fn clock_corrections_recheck_metadata_and_refuse_edits_to_undo_outputs() -> Result<()> {
    let dir = workspace()?;
    let log = dir.path().join("history");
    let source = dir.path().join("image.jpg");
    let mut data = photo(true)?;
    fs::write(&source, &data)?;
    let steps = [Rule::Clock(Clock {
        minutes: 12,
        ..Default::default()
    })
    .into()];
    let files = std::slice::from_ref(&source);
    let rows = plan::preview(files, &steps);
    assert_eq!(rows[0].relative(), "image - corrected.jpg");
    let mutate = |path: &Path, data: &[u8]| -> Result<()> {
        let time = fs::metadata(path)?.modified()?;
        fs::write(path, data)?;
        fs::File::options()
            .write(true)
            .open(path)?
            .set_modified(time)?;
        Ok(())
    };
    data[12 + 112 + 18] = b'1';
    let report = history::apply(&log, &rows, &steps, |_, _, _| {
        mutate(&source, &data).unwrap();
        true
    })?;
    assert_eq!(report.done, 0);
    assert!(!rows[0].target.exists());
    let rows = plan::preview(files, &steps);
    assert_eq!(history::apply(&log, &rows, &steps, go)?.done, 1);
    assert!(plan::preview(files, &steps)[0].issue.is_some());
    let output = &rows[0].target;
    mutate(output, &data)?;
    let run = history::list(&log)?.remove(0);
    assert_eq!(history::undo(&run, false, go)?.done, 0);
    assert_eq!(fs::read(output)?, data);
    assert_eq!(fs::read(source)?, data);
    Ok(())
}

#[test]
fn standalone_capture_tag_is_supported_but_ambiguous_blocks_and_lossy_rules_are_not() -> Result<()>
{
    let dir = workspace()?;
    let files = [dir.path().join("single.jpeg")];
    let mut original = photo(true)?;
    original[12 + 10..12 + 12].copy_from_slice(&0x010eu16.to_le_bytes());
    original[12 + 52..12 + 54].copy_from_slice(&0x9286u16.to_le_bytes());
    fs::write(&files[0], &original)?;
    let zero = [Rule::Clock(Clock::default()).into()];
    let initial = plan::preview(&files, &zero);
    assert!(!initial[0].changed());
    assert_eq!(initial[0].clock.as_ref().unwrap().changes.len(), 1);
    let earlier: Step = Rule::Clock(Clock {
        earlier: true,
        seconds: 45,
        ..Default::default()
    })
    .into();
    let rows = plan::preview(&files, std::slice::from_ref(&earlier));
    assert_eq!(
        rows[0].clock.as_ref().unwrap().capture().after,
        "2024-02-29 23:59:45"
    );
    let lossy = [earlier.clone(), Rule::Convert(Format::Jpeg).into()];
    assert!(plan::preview(&files, &lossy)[0].issue.is_some());
    let app1_end = 4 + u16::from_be_bytes([original[4], original[5]]) as usize;
    let duplicate = original[2..app1_end].to_vec();
    original.splice(app1_end..app1_end, duplicate);
    fs::write(&files[0], original)?;
    let rows = plan::preview(&files, &[earlier]);
    assert!(
        rows[0]
            .skipped
            .as_deref()
            .unwrap()
            .contains("Multiple EXIF")
    );
    Ok(())
}
