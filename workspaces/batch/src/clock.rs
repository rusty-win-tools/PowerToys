use crate::exif::{self, Slot};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{self, Seek, SeekFrom, Write},
};
use time::{Date, Duration, PrimitiveDateTime};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    pub pair: bool,
    pub recorded: String,
    pub actual: String,
    pub earlier: bool,
    pub days: u32,
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
}

impl Clock {
    pub fn offset(&self) -> Result<i64> {
        if self.pair {
            let recorded = parse(self.recorded.trim(), b'-').context("Check the camera reading")?;
            let actual = parse(self.actual.trim(), b'-').context("Check the correct time")?;
            return Ok((actual - recorded).whole_seconds());
        }
        ensure!(
            self.hours < 24 && self.minutes < 60 && self.seconds < 60,
            "Invalid offset"
        );
        let seconds = i64::from(self.days) * 86400
            + i64::from(self.hours) * 3600
            + i64::from(self.minutes) * 60
            + i64::from(self.seconds);
        Ok(if self.earlier { -seconds } else { seconds })
    }
}

pub fn describe(seconds: i64) -> String {
    let n = seconds.unsigned_abs();
    let sign = if seconds < 0 { "−" } else { "+" };
    format!(
        "{sign}{} d  {:02}:{:02}:{:02}",
        n / 86400,
        n / 3600 % 24,
        n / 60 % 60,
        n % 60
    )
}

fn parse(s: &str, separator: u8) -> Result<PrimitiveDateTime> {
    let b = s.as_bytes();
    ensure!(
        b.len() == 19
            && b.iter().enumerate().all(|(i, &c)| match i {
                4 | 7 => c == separator,
                10 => c == b' ',
                13 | 16 => c == b':',
                _ => c.is_ascii_digit(),
            }),
        "Expected a complete date and time including seconds"
    );
    let year = s[..4].parse()?;
    ensure!(year > 0, "Invalid year");
    let date =
        Date::from_calendar_date(year, s[5..7].parse::<u8>()?.try_into()?, s[8..10].parse()?)?;
    Ok(date.with_hms(s[11..13].parse()?, s[14..16].parse()?, s[17..].parse()?)?)
}

fn display(date: PrimitiveDateTime) -> String {
    format!(
        "{} {:02}:{:02}:{:02}",
        date.date(),
        date.hour(),
        date.minute(),
        date.second()
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    slot: Slot,
    pub before: String,
    pub after: String,
}

impl Change {
    pub fn description(&self) -> String {
        format!("{}: {} → {}", self.slot.name(), self.before, self.after)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub changes: Vec<Change>,
    pub offset: i64,
}

impl Edit {
    pub fn read(file: &File, offset: i64) -> Result<Self> {
        let mut changes = Vec::new();
        for slot in exif::slots(file)? {
            let date = parse(std::str::from_utf8(&slot.value)?, b':').context(slot.name())?;
            let after = date
                .checked_add(Duration::seconds(offset))
                .context("Date would overflow")?;
            ensure!(
                (1..=9999).contains(&after.year()),
                "Date would leave the EXIF year range"
            );
            changes.push(Change {
                slot,
                before: display(date),
                after: display(after),
            });
        }
        Ok(Self { changes, offset })
    }

    pub fn capture(&self) -> &Change {
        &self.changes[0]
    }

    pub fn details(&self) -> String {
        self.changes
            .iter()
            .map(Change::description)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn render(&self, mut source: &File, staging: &mut File) -> Result<()> {
        ensure!(
            self.offset != 0 && Self::read(source, self.offset)? == *self,
            "EXIF changed since preview"
        );
        source.rewind()?;
        let copied = io::copy(&mut source, staging)?;
        ensure!(
            copied == source.metadata()?.len(),
            "JPEG changed while copying"
        );
        for change in &self.changes {
            let value = change.after.replace('-', ":");
            ensure!(
                value.len() == 19 && change.slot.position + 20 <= copied,
                "Unsafe EXIF date location"
            );
            staging.seek(SeekFrom::Start(change.slot.position))?;
            staging.write_all(value.as_bytes())?;
        }
        staging.flush()?;
        Ok(())
    }
}
