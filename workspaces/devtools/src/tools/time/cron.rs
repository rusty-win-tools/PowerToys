use super::*;

struct ScheduleField {
    values: Vec<u32>,
    wildcard: bool,
}

impl ScheduleField {
    fn parse(source: &str, min: usize, max: usize, aliases: &[&str]) -> Result<Self, String> {
        let parse = |s: &str, end: bool| {
            if let Some(i) = aliases.iter().position(|v| v.eq_ignore_ascii_case(s)) {
                return Ok(if end && s.eq_ignore_ascii_case("SUN") {
                    7
                } else {
                    i + min
                });
            }
            whole(s, "Value", min, max)
        };
        let mut set = [false; 60];
        for part in source.split(',') {
            let (range, step) = match part.split_once('/') {
                Some((range, step)) => (range, whole(step, "Step", 1, max + 1 - min)?),
                None => (part, 1),
            };
            let (start, end) = if range == "*" {
                (min, max)
            } else if let Some((a, b)) = range.split_once('-') {
                let first = parse(a, false)?;
                (first, parse(b, first != 0)?)
            } else {
                let v = parse(range, false)?;
                (v, if part.contains('/') { max } else { v })
            };
            if start > end {
                return Err(
                    "Ranges cannot run backwards. Use two ranges separated by a comma.".into(),
                );
            }
            for n in (start..=end).step_by(step) {
                set[if max == 7 && n == 7 { 0 } else { n }] = true;
            }
        }
        let values = (min..=max).filter(|&i| set[i]).map(|i| i as u32).collect();
        Ok(Self {
            values,
            wildcard: source.starts_with('*'),
        })
    }

    fn description(&self) -> String {
        self.values
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub fn run(r: &Request) -> Done {
    let fields: Vec<_> = r.text.split_whitespace().collect();
    let [minute, hour, day, month, weekday] = fields.as_slice() else {
        return Err(
            "Expected 5 fields: minute hour day month weekday. No seconds or command.".into(),
        );
    };
    let count = r.count(1, "Results", 1, 50)?;
    let month_names = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    let week_names = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
    let minutes = ScheduleField::parse(minute, 0, 59, &[]).map_err(|e| format!("Minute: {e}"))?;
    let hours = ScheduleField::parse(hour, 0, 23, &[]).map_err(|e| format!("Hour: {e}"))?;
    let days = ScheduleField::parse(day, 1, 31, &[]).map_err(|e| format!("Day: {e}"))?;
    let months =
        ScheduleField::parse(month, 1, 12, &month_names).map_err(|e| format!("Month: {e}"))?;
    let weekdays =
        ScheduleField::parse(weekday, 0, 7, &week_names).map_err(|e| format!("Weekday: {e}"))?;
    let start = if r.arg(0).trim().eq_ignore_ascii_case("now") {
        Utc::now().naive_utc()
    } else {
        local(r.arg(0))?
    };
    let mut out = String::from("Next runs · UTC\n");
    let use_both = days.wildcard || weekdays.wildcard;
    let mut found = 0;
    'dates: for offset in 0..=3660 {
        r.check()?;
        let date = start.date() + Days::new(offset);
        if date.year() > 9999 {
            break;
        }
        if !months.values.contains(&date.month()) {
            continue;
        }
        let dom = days.values.contains(&date.day());
        let dow = weekdays
            .values
            .contains(&date.weekday().num_days_from_sunday());
        let matches = if use_both { dom && dow } else { dom || dow };
        if !matches {
            continue;
        }
        for &hour in &hours.values {
            for &minute in &minutes.values {
                let time = date.and_hms_opt(hour, minute, 0).unwrap();
                if time > start {
                    let _ = writeln!(out, "{}", time.format("%a  %Y-%m-%d  %H:%M"));
                    found += 1;
                    if found == count {
                        break 'dates;
                    }
                }
            }
        }
    }
    if found == 0 {
        return Err("No occurrence in the next ten years. Check the day and month.".into());
    }
    if found < count {
        out.push_str("\nReached the ten-year search limit.\n");
    }
    let _ = write!(
        out,
        "\nMinutes   {}\nHours     {}\nDays      {}\nMonths    {}\nWeekdays  {} (Sunday = 0)\n\nDay and weekday use {}.",
        minutes.description(),
        hours.description(),
        days.description(),
        months.description(),
        weekdays.description(),
        if use_both { "AND" } else { "OR" }
    );
    plain(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_exclude_anchor_and_skip_weekends() {
        let (tool, mut r) = sample("cron");
        r.options[0] = "2026-02-06 17:30".into();
        let out = tool.run(&r).unwrap().text;
        assert!(out.contains("Fri  2026-02-06  17:45\nMon  2026-02-09  09:00"));
    }

    #[test]
    fn weekday_or_month_day_and_impossible_dates() {
        let (tool, mut r) = sample("cron");
        r.options[0] = "2026-01-31 00:00".into();
        r.text = "0 0 1 FEB MON".into();
        let out = tool.run(&r).unwrap().text;
        assert!(out.contains("Sun  2026-02-01") && out.contains("Mon  2026-02-02"));
        for s in [
            "0 10 31 2 *",
            "*/0 * * * *",
            "60 * * * *",
            "0 12 * * MON-FRI-THU",
        ] {
            r.text = s.into();
            assert!(tool.run(&r).is_err());
        }
    }
}
