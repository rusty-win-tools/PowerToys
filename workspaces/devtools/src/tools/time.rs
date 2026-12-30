mod cron;

use super::*;
use chrono::{
    DateTime, Datelike, Days, LocalResult, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc,
    Weekday,
};
use chrono_tz::Tz;
use std::fmt::Write;
use ulid::Ulid;
use uuid::Uuid;

pub const TOOLS: &[Tool] = &[
    Tool::new("epoch", "Unix timestamp", "Enter an integer epoch, an RFC 3339 time with offset, or now. Choose the unit for integer input.", "epoch unix time milliseconds seconds utc iso 8601", "2026-04-16T12:34:56.789+02:00", epoch)
        .options(&[Choice("Integer unit", &["Seconds", "Milliseconds", "Microseconds", "Nanoseconds"]), Value("Show in", "UTC")]),
    Tool::new("zones", "Time zones", "Enter local YYYY-MM-DD HH:MM[:SS]. Use IANA names. Ambiguous daylight-saving hours show both instants.", "convert clock daylight saving dst timezone", "2026-03-18 09:30", zones)
        .options(&[Value("From", "America/New_York"), Value("To", "Europe/London")]),
    Tool::new("zone-list", "Zone directory", "Filter IANA time zone names and current UTC offsets. Leave blank to list all.", "reference timezone cities offset tz", "Pacific", directory)
        .input(Input::Optional),
    Tool::new("interval", "Date difference", "Enter the start date as YYYY-MM-DD. Count days and weekdays up to but excluding the end. Holidays not applied.", "calendar interval weekdays working days", "2026-02-01", interval)
        .options(&[Value("End date", "2026-03-01")]),
    Tool::new("date-math", "Date arithmetic", "Shift a YYYY-MM-DD date by a signed number. Weekdays skip Saturdays and Sundays, not holidays.", "add subtract calendar business days", "2026-03-20", date_math)
        .options(&[Value("Amount", "10"), Choice("Unit", &["Days", "Weeks", "Weekdays"])]),
    Tool::new("week", "ISO week calendar", "Enter a date (YYYY-MM-DD) or ISO week date (YYYY-Www-d, Monday = 1).", "calendar week number ordinal quarter day", "2025-12-31", week),
    Tool::new("duration", "Duration converter", "Enter HH:MM:SS or a decimal quantity. A day is 24 hours; supports millisecond precision.", "time seconds minutes milliseconds hours timespan", "36:12:45.500", duration)
        .options(&[Choice("Number unit", &["Seconds", "Milliseconds", "Minutes", "Hours", "Days"])]),
    Tool::new("timecode", "Video timecode", "Convert a zero-based frame count or HH:MM:SS:FF. Drop-frame (DF) notation uses HH:MM:SS;FF.", "frames fps SMPTE duration video drop frame", "17982", timecode)
        .options(&[Choice("Frame rate", &["29.97 DF", "59.94 DF", "23.976", "24", "25", "30", "50", "60"])]),
    Tool::new("calendar", "Calendar event", "First line: title. Remaining lines: notes. Set local YYYY-MM-DD HH:MM and an IANA zone. Exports an .ics file without sending invites.", "icalendar ics meeting event schedule", "Studio review\nWalk through the new layout.", calendar)
        .options(&[Value("Local start", "2027-02-01 10:00"), Value("Zone", "UTC"), Value("Minutes", "30"), Value("Location", "")]),
    Tool::new("cron", "Cron explorer", "Five fields in UTC: minute hour day month weekday. Supports lists, ranges, steps and three-letter names. Sunday = 0 or 7.", "schedule next dates crontab helper", "*/15 9-17 * * MON-FRI", cron::run)
        .options(&[Value("After (UTC)", "now"), Value("Results", "8")]),
    Tool::new("uuid", "UUID generator", "Generate UUIDs for records or sample data. Version 7 includes a timestamp. Not for secrets.", "guid unique identifiers v4 v7", "", uuid)
        .input(Input::None).options(&[Choice("Version", &["v4", "v7"]), Value("Count", "5"), Flag("Uppercase", false), Flag("Hyphens", true)]),
    Tool::new("ulid", "ULID generator", "Generate monotonic, sortable 26-character record IDs. The first 48 bits encode the current millisecond.", "identifier unique sortable generate", "", ulid)
        .input(Input::None).options(&[Value("Count", "5")]),
    Tool::new("id", "ID inspector", "Inspect one UUID or ULID, its canonical representation, bytes and embedded timestamp if available.", "uuid ulid guid timestamp parse decode", "01ARZ3NDEKTSV4RRFFQ69G5FAV", inspect),
];

fn zone(s: &str) -> Result<Tz, String> {
    s.trim()
        .parse()
        .map_err(|_| format!("Unknown zone {s:?}. Use the Zone directory, e.g. Asia/Tokyo."))
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

fn epoch(r: &Request) -> Done {
    let zone = zone(r.arg(1))?;
    let input = r.text.trim();
    let utc = if input.eq_ignore_ascii_case("now") {
        Utc::now()
    } else if let Ok(n) = input.parse::<i64>() {
        match r.arg(0) {
            "Milliseconds" => DateTime::from_timestamp_millis(n),
            "Microseconds" => DateTime::from_timestamp_micros(n),
            "Nanoseconds" => Some(DateTime::from_timestamp_nanos(n)),
            _ => DateTime::from_timestamp(n, 0),
        }
        .ok_or("Timestamp is out of range. Check the integer unit.")?
    } else {
        DateTime::parse_from_rfc3339(input)
            .map_err(|_| "Use now, a signed integer or RFC 3339, e.g. 2026-04-15T10:20:30Z.")?
            .to_utc()
    };
    if !(1..=9999).contains(&utc.year()) || utc.timestamp_subsec_nanos() >= 1_000_000_000 {
        return Err("Use years 0001–9999 without leap seconds. Confirm the epoch unit.".into());
    }
    let nanos = utc
        .timestamp_nanos_opt()
        .map_or_else(|| "outside i64 range".into(), |n| n.to_string());
    plain(format!(
        "UTC   {}\n{zone}   {}\n\nSeconds        {}\nMilliseconds   {}\nMicroseconds   {}\nNanoseconds    {nanos}\n\nInteger timestamps round down.",
        stamp(utc),
        utc.with_timezone(&zone).to_rfc3339(),
        utc.timestamp(),
        utc.timestamp_millis(),
        utc.timestamp_micros()
    ))
}

fn local(s: &str) -> Result<NaiveDateTime, String> {
    let text = s.trim().replace('T', " ");
    let dt = NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M"))
        .map_err(|_| "Use YYYY-MM-DD HH:MM[:SS], e.g. 2026-05-04 15:30.")?;
    if !(1..=9999).contains(&dt.year()) {
        return Err("Use a year between 0001 and 9999.".into());
    }
    Ok(dt)
}

fn zones(r: &Request) -> Done {
    let (from, to) = (zone(r.arg(0))?, zone(r.arg(1))?);
    let time = local(&r.text)?;
    let row = |t: DateTime<Tz>| {
        format!(
            "{}  {from}\n{}  {to}\n{}  UTC",
            t.to_rfc3339(),
            t.with_timezone(&to).to_rfc3339(),
            stamp(t.to_utc())
        )
    };
    match from.from_local_datetime(&time) {
        LocalResult::Single(t) => plain(row(t)),
        LocalResult::Ambiguous(a,b) => plain(format!("Ambiguous local time · two possibilities\n\n{}\n\n{}", row(a), row(b))),
        LocalResult::None => Err("This local time does not exist in the source zone (clock change). Try an adjacent hour.".into()),
    }
}

fn directory(r: &Request) -> Done {
    let now = Utc::now();
    reference(
        &r.text,
        chrono_tz::TZ_VARIANTS.iter().map(|tz| {
            let here = now.with_timezone(tz);
            format!("{}   {tz}", here.format("%:z"))
        }),
    )
}

fn date(s: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
        .ok()
        .filter(|d| (1..=9999).contains(&d.year()))
        .ok_or_else(|| "Use a valid YYYY-MM-DD calendar date (year 0001–9999).".into())
}

fn weekday(d: NaiveDate) -> bool {
    !matches!(d.weekday(), Weekday::Sat | Weekday::Sun)
}

fn interval(r: &Request) -> Done {
    let (start, end) = (
        date(&r.text)?,
        date(r.arg(0)).map_err(|e| format!("End date: {e}"))?,
    );
    if end < start {
        return Err("The end must be on or after the start date.".into());
    }
    let days = (end - start).num_days() as u64;
    let work = days / 7 * 5
        + (0..days % 7)
            .filter(|&i| weekday(start + Days::new(i)))
            .count() as u64;
    plain(format!(
        "Calendar days   {days}\nWeekdays        {work}\nWeekend days    {}\n\n{} weeks, {} days\n\n{start} inclusive → {end} exclusive",
        days - work,
        days / 7,
        days % 7
    ))
}

fn date_math(r: &Request) -> Done {
    let mut day = date(&r.text)?;
    let count = r
        .arg(0)
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|n| n.unsigned_abs() <= 100_000)
        .ok_or("Use a signed whole amount between -100000 and 100000.")?;
    if r.arg(1) == "Weekdays" {
        let mut left = count.unsigned_abs();
        while left > 0 {
            day += chrono::Duration::days(count.signum());
            if weekday(day) {
                left -= 1;
            }
        }
    } else {
        day += chrono::Duration::days(if r.arg(1) == "Weeks" {
            count * 7
        } else {
            count
        });
    }
    if !(1..=9999).contains(&day.year()) {
        return Err("The result is outside years 0001–9999.".into());
    }
    plain(day.format("%Y-%m-%d\n%A, %B %-d, %Y").to_string())
}

fn week(r: &Request) -> Done {
    let d = if r.text.contains("-W") {
        NaiveDate::parse_from_str(r.text.trim(), "%G-W%V-%u")
            .map_err(|_| "Use an ISO week date like 2026-W01-3.")?
    } else {
        date(&r.text)?
    };
    if !(1..=9999).contains(&d.year()) {
        return Err("Date outside years 0001–9999.".into());
    }
    let monday = d - Days::new(d.weekday().num_days_from_monday() as u64);
    plain(format!(
        "{}  ·  {}\nISO week date   {}\nDay of year     {}\nQuarter         Q{}\n\nWeek from {monday} to {}",
        d,
        d.weekday(),
        d.format("%G-W%V-%u"),
        d.ordinal(),
        (d.month0() / 3) + 1,
        monday + Days::new(6)
    ))
}

fn duration(r: &Request) -> Done {
    let s = r.text.trim();
    let seconds = if s.contains(':') {
        let fields: Vec<_> = s.split(':').collect();
        let [h, m, sec] = fields.as_slice() else {
            return Err("Use HH:MM:SS, e.g. 01:23:45.250.".into());
        };
        let seconds = number(sec, "Seconds")?;
        if !(0.0..60.0).contains(&seconds) {
            return Err("Seconds must be at least 0 and less than 60.".into());
        }
        (whole(h, "Hours", 0, 100_000_000)? * 3600 + whole(m, "Minutes", 0, 59)? * 60) as f64
            + seconds
    } else {
        number(s, "Duration")?
            * match r.arg(0) {
                "Milliseconds" => 0.001,
                "Minutes" => 60.,
                "Hours" => 3600.,
                "Days" => 86400.,
                _ => 1.,
            }
    };
    if !(0.0..=3.6e11).contains(&seconds) {
        return Err("Use a duration between zero and 100 million hours.".into());
    }
    let ms = (seconds * 1000.).round() as u64;
    let value = ms as f64 / 1000.;
    plain(format!(
        "{:02}:{:02}:{:02}.{:03}\n\nDays           {}\nHours          {}\nMinutes        {}\nSeconds        {}\nMilliseconds   {ms}",
        ms / 3600000,
        ms / 60000 % 60,
        ms / 1000 % 60,
        ms % 1000,
        math::fmt(value / 86400.),
        math::fmt(value / 3600.),
        math::fmt(value / 60.),
        math::fmt(value)
    ))
}

fn timecode(r: &Request) -> Done {
    let (fps, drop, fractional) = match r.arg(0) {
        "29.97 DF" => (30, 2, true),
        "59.94 DF" => (60, 4, true),
        "23.976" => (24, 0, true),
        _ => (r.count(0, "Frame rate", 1, 120)?, 0, false),
    };
    let input = r.text.trim();
    let sep = if drop > 0 { ';' } else { ':' };
    let frames = if input.contains(':') {
        let (time, frame) = input
            .rsplit_once(sep)
            .ok_or("Use a semicolon before the frame number at drop-frame rates.")?;
        let parts = time.split(':').collect::<Vec<_>>();
        let [h, m, s] = parts.as_slice() else {
            return Err("Use HH:MM:SS:FF or HH:MM:SS;FF for drop-frame.".into());
        };
        let minutes = whole(h, "Hours", 0, 999_999)? * 60 + whole(m, "Minutes", 0, 59)?;
        let seconds = whole(s, "Seconds", 0, 59)?;
        let frame = whole(frame, "Frame", 0, fps - 1)?;
        if !minutes.is_multiple_of(10) && seconds == 0 && frame < drop {
            return Err(format!(
                "Dropped timecode label. Frame numbering starts at {drop:02} in this minute."
            ));
        }
        (minutes * 60 + seconds) * fps + frame - drop * (minutes - minutes / 10)
    } else {
        whole(
            input,
            "Frame count",
            0,
            1_000_000 * 3600 * fps - drop * 54_000_000 - 1,
        )?
    };
    let ten_minutes = fps * 600 - drop * 9;
    let extra_minutes = (frames % ten_minutes).saturating_sub(drop) / (fps * 60 - drop);
    let label = frames + drop * (9 * (frames / ten_minutes) + extra_minutes);
    let s = label / fps;
    let seconds = frames as f64 / fps as f64 * if fractional { 1.001 } else { 1. };
    plain(format!(
        "{:02}:{:02}:{:02}{sep}{:02}\n\nFrames      {frames}\nSeconds     {seconds:.6}\nFrame rate  {}",
        s / 3600,
        s / 60 % 60,
        s % 60,
        label % fps,
        r.arg(0)
    ))
}

fn event_field(out: &mut String, key: &str, text: &str) -> Result<(), String> {
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err("Remove control characters from the title, location and notes.".into());
    }
    let value = text
        .replace('\\', "\\\\")
        .replace(',', "\\,")
        .replace(';', "\\;")
        .replace("\r\n", "\n")
        .replace(['\r', '\n'], "\\n");
    let field = format!("{key}:{value}");
    let mut rest = field.as_str();
    let mut max = 75;
    while rest.len() > max {
        let end = rest.floor_char_boundary(max);
        out.push_str(&rest[..end]);
        out.push_str("\r\n ");
        rest = &rest[end..];
        max = 74;
    }
    out.push_str(rest);
    out.push_str("\r\n");
    Ok(())
}

fn calendar(r: &Request) -> Done {
    let (title, notes) = r.text.split_once('\n').unwrap_or((&r.text, ""));
    if title.trim().is_empty() {
        return Err("Enter an event title on the first line.".into());
    }
    let start = zone(r.arg(1))?.from_local_datetime(&local(r.arg(0))?).single()
        .ok_or("Local time is ambiguous or missing during a clock change. Use an unambiguous time or UTC.")?.to_utc();
    let end = start + chrono::Duration::minutes(r.count(2, "Minutes", 1, 525_600)? as i64);
    if start.year() < 1 || end.year() > 9999 {
        return Err("Use a UTC event date in years 0001–9999.".into());
    }
    let fmt = "%Y%m%dT%H%M%SZ";
    let mut out = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Rusty//DevTools//EN\r\nBEGIN:VEVENT\r\nUID:{}\r\nDTSTAMP:{}\r\nDTSTART:{}\r\nDTEND:{}\r\n",
        Uuid::new_v4(),
        Utc::now().format(fmt),
        start.format(fmt),
        end.format(fmt)
    );
    event_field(&mut out, "SUMMARY", title.trim())?;
    if !notes.trim().is_empty() {
        event_field(&mut out, "DESCRIPTION", notes.trim())?;
    }
    if !r.arg(3).trim().is_empty() {
        event_field(&mut out, "LOCATION", r.arg(3).trim())?;
    }
    out.push_str("END:VEVENT\r\nEND:VCALENDAR\r\n");
    Ok(Output::new(out, "ics"))
}

fn uuid(r: &Request) -> Done {
    let count = r.count(1, "Count", 1, 5000)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let id = if r.arg(0) == "v7" {
            Uuid::now_v7()
        } else {
            Uuid::new_v4()
        };
        let mut text = if r.on(3) {
            id.hyphenated().to_string()
        } else {
            id.simple().to_string()
        };
        if r.on(2) {
            text.make_ascii_uppercase();
        }
        out.push(text);
    }
    plain(out.join("\n"))
}

fn ulid(r: &Request) -> Done {
    let count = r.count(0, "Count", 1, 5000)?;
    let mut generator = ulid::Generator::new();
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let id = generator
            .generate()
            .map_err(|e| format!("Could not generate ULID: {e}"))?;
        out.push(id.to_string());
    }
    plain(out.join("\n"))
}

fn inspect(r: &Request) -> Done {
    let s = r.text.trim();
    let mut out = String::new();
    let time = if s.len() == 26 {
        let id = s
            .parse::<Ulid>()
            .map_err(|_| "Invalid ULID. Use 26 Crockford Base32 characters.")?;
        if !id.to_string().eq_ignore_ascii_case(s) {
            return Err("Not a canonical ULID.".into());
        }
        let _ = writeln!(out, "ULID\n{id}\n\nBytes  {:02X?}", id.to_bytes());
        DateTime::from_timestamp_millis(id.timestamp_ms() as i64)
    } else {
        let id = Uuid::parse_str(s)
            .map_err(|_| "Enter a valid UUID (32 hex digits, optional hyphens) or ULID.")?;
        let _ = writeln!(
            out,
            "UUID v{}  ·  {:?}\n{id}\n{}\n\nBytes  {:02X?}",
            id.get_version_num(),
            id.get_variant(),
            id.simple(),
            id.as_bytes()
        );
        id.get_timestamp().and_then(|t| {
            let (seconds, nanos) = t.to_unix();
            DateTime::from_timestamp(seconds as i64, nanos)
        })
    };
    if let Some(t) = time {
        let _ = writeln!(
            out,
            "\nTimestamp   {}\nUnix ms     {}",
            stamp(t),
            t.timestamp_millis()
        );
    }
    plain(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_epoch_and_iso_week_cross_year_boundaries() {
        let (tool, mut r) = sample("epoch");
        r.text = "-1".into();
        r.options[0] = "Milliseconds".into();
        assert!(
            tool.run(&r)
                .unwrap()
                .text
                .contains("1969-12-31T23:59:59.999Z")
        );
        let (tool, r) = sample("week");
        assert!(tool.run(&r).unwrap().text.contains("2026-W01-3"));
    }

    #[test]
    fn daylight_saving_gaps_and_overlaps_are_explicit() {
        let (tool, mut r) = sample("zones");
        r.text = "2026-03-08 02:30".into();
        assert!(tool.run(&r).is_err());
        r.text = "2026-11-01 01:30".into();
        let output = tool.run(&r).unwrap().text;
        assert!(output.contains("05:30:00Z") && output.contains("06:30:00Z"));
    }

    #[test]
    fn drop_frame_skips_labels_but_not_every_tenth_minute() {
        let (tool, mut r) = sample("timecode");
        assert!(tool.run(&r).unwrap().text.starts_with("00:10:00;00"));
        r.text = "00:01:00;00".into();
        assert!(tool.run(&r).is_err());
        r.text = "00:01:00;02".into();
        assert!(tool.run(&r).unwrap().text.contains("Frames      1800"));
    }

    #[test]
    fn calendar_converts_to_utc_and_folds_utf8_without_inserting_fields() {
        let (tool, mut r) = sample("calendar");
        r.text = format!("Review, tea; notes\n{}\nMore", "雪".repeat(100));
        r.options[1] = "Asia/Tokyo".into();
        let out = tool.run(&r).unwrap().text;
        assert!(out.contains("DTSTART:20270201T010000Z\r\nDTEND:20270201T013000Z"));
        assert!(out.contains("SUMMARY:Review\\, tea\\; notes"));
        assert!(out.lines().all(|line| line.len() <= 75));
        assert!(
            out.replace("\r\n ", "")
                .contains(&format!("{}\\nMore", "雪".repeat(100)))
        );
    }

    #[test]
    fn generated_ids_are_readable_and_monotonic() {
        let (gen_tool, r) = sample("ulid");
        let text = gen_tool.run(&r).unwrap().text;
        assert!(text.lines().is_sorted());
        let (tool, mut r) = sample("id");
        for s in text.lines() {
            r.text = s.into();
            assert!(tool.run(&r).unwrap().text.contains("Unix ms"));
        }
        r.text = Uuid::now_v7().to_string();
        assert!(tool.run(&r).unwrap().text.contains("Timestamp"));
    }
}
