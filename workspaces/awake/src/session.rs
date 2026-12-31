use chrono::{DateTime, LocalResult, NaiveTime, TimeZone, Utc};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub const MAX_TIMER: Duration = Duration::from_secs(24 * 60 * 60);
const EXTRA: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy)]
pub struct Now {
    pub wall: DateTime<Utc>,
    pub tick: Instant,
}

impl Now {
    pub fn read() -> Self {
        Self {
            wall: Utc::now(),
            tick: Instant::now(),
        }
    }
}

pub fn next_time<T: TimeZone>(
    zone: &T,
    now: DateTime<Utc>,
    input: &str,
) -> Result<DateTime<Utc>, String> {
    let invalid = "Enter a local time from 00:00 to 23:59.";
    let (hour, minute) = input.trim().split_once(':').ok_or(invalid)?;
    if !(1..=2).contains(&hour.len())
        || minute.len() != 2
        || !hour
            .bytes()
            .chain(minute.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(invalid.into());
    }
    let time = NaiveTime::from_hms_opt(
        hour.parse().map_err(|_| invalid)?,
        minute.parse().map_err(|_| invalid)?,
        0,
    )
    .ok_or(invalid)?;
    let local = now.with_timezone(zone).naive_local();
    let today = local.date();
    for day in [today, today.succ_opt().ok_or(invalid)?] {
        let at = day.and_time(time);
        let next = match zone.from_local_datetime(&at) {
            LocalResult::Single(dt) => dt.to_utc(),
            LocalResult::Ambiguous(first, second) => {
                if first.to_utc() > now {
                    first.to_utc()
                } else {
                    second.to_utc()
                }
            }
            LocalResult::None if at < local => continue,
            LocalResult::None => {
                return Err("That local time is skipped by a clock change. Pick another.".into());
            }
        };
        if next > now {
            return Ok(next);
        }
    }
    Err(invalid.into())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    Timer(Duration),
    Until(DateTime<Utc>),
    Manual,
}

impl Limit {
    pub fn minutes(input: &str) -> Result<Self, String> {
        match input.trim().parse::<u64>() {
            Ok(n @ 1..=1440) => Ok(Self::Timer(Duration::from_secs(n * 60))),
            _ => Err("Enter a whole number from 1 to 1440 minutes.".into()),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Power {
    pub plugged: Option<bool>,
    pub percent: Option<u8>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Guard {
    Off,
    PluggedIn,
    Reserve(u8),
}

impl Guard {
    pub fn check(self, power: Power) -> Result<(), String> {
        match (self, power.plugged, power.percent) {
            (Self::Off, ..) | (_, Some(true), _) => Ok(()),
            (_, None, _) => Err("Power source unknown. Check the charger or battery rule.".into()),
            (Self::PluggedIn, Some(false), _) => Err("Not plugged in. Connect the charger.".into()),
            (Self::Reserve(_), _, None) => {
                Err("Battery level unavailable on battery power.".into())
            }
            (Self::Reserve(limit), _, Some(n)) if n <= limit => {
                Err(format!("Battery at {n}% (stop at {limit}%)."))
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Process {
    pub name: String,
    pub pid: u32,
    pub created: u64,
}

#[derive(Clone)]
pub struct Plan {
    pub screen: bool,
    pub limit: Limit,
    pub guard: Guard,
    pub process: Option<Process>,
}

#[derive(Clone)]
pub struct Session {
    pub plan: Plan,
    pub started: Now,
}

impl Session {
    pub fn elapsed(&self, now: Now) -> Duration {
        now.tick.saturating_duration_since(self.started.tick)
    }

    pub fn total(&self) -> Option<Duration> {
        match self.plan.limit {
            Limit::Manual => None,
            Limit::Timer(d) => Some(d),
            Limit::Until(at) => Some((at - self.started.wall).to_std().unwrap_or_default()),
        }
    }

    pub fn remaining(&self, now: Now) -> Option<Duration> {
        let left = self.total()?.saturating_sub(self.elapsed(now));
        // A clock adjustment can end an "until" hold early but cannot silently extend it.
        if let Limit::Until(at) = self.plan.limit {
            return Some(left.min((at - now.wall).to_std().unwrap_or_default()));
        }
        Some(left)
    }

    pub fn can_extend(&self) -> bool {
        matches!(self.plan.limit, Limit::Timer(d) if d <= MAX_TIMER - EXTRA)
    }
}

#[derive(Clone)]
pub struct Record {
    pub started: DateTime<Utc>,
    pub elapsed: Duration,
    pub screen: bool,
    pub process: Option<String>,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Requirement {
    System,
    Display,
}

pub trait Request {
    fn set(&mut self, what: Requirement, enable: bool) -> Result<(), String>;
}

pub trait Host {
    type Request: Request;
    type Watch;
    fn create(&self) -> Result<Self::Request, String>;
    fn watch(&self, process: &Process) -> Result<Self::Watch, String>;
    fn running(&self, watch: &Self::Watch) -> Result<bool, String>;
}

pub enum Action {
    Start(Plan),
    Stop,
    Extend,
    Screen(bool),
}

struct Active<H: Host> {
    session: Session,
    request: Option<H::Request>,
    watch: Option<H::Watch>,
}

impl<H: Host> Active<H> {
    fn set_screen(&mut self, screen: bool) -> Result<(), String> {
        if screen != self.session.plan.screen {
            self.request
                .as_mut()
                .expect("live request")
                .set(Requirement::Display, screen)?;
            self.session.plan.screen = screen;
        }
        Ok(())
    }

    fn release(&mut self) -> Result<(), String> {
        let Some(mut request) = self.request.take() else {
            return Ok(());
        };
        let display = if self.session.plan.screen {
            request.set(Requirement::Display, false)
        } else {
            Ok(())
        };
        let system = request.set(Requirement::System, false);
        display.and(system)
    }
}

impl<H: Host> Drop for Active<H> {
    fn drop(&mut self) {
        // Also covers worker shutdown, unwinding and a partially successful Start.
        let _ = self.release();
    }
}

pub struct Engine<H: Host> {
    host: H,
    active: Option<Active<H>>,
    pub history: VecDeque<Record>,
}

impl<H: Host> Engine<H> {
    pub fn new(host: H) -> Self {
        Self {
            host,
            active: None,
            history: VecDeque::new(),
        }
    }

    pub fn current(&self) -> Option<&Session> {
        self.active.as_ref().map(|a| &a.session)
    }

    fn start(&mut self, mut plan: Plan, now: Now, power: Power) -> Result<(), String> {
        if self.active.is_some() {
            return Err("Stop the current session first.".into());
        }
        match plan.limit {
            Limit::Timer(d) if d.is_zero() || d > MAX_TIMER => {
                return Err("Pick a timer up to 24 hours.".into());
            }
            Limit::Until(deadline) if deadline <= now.wall => {
                return Err("That time has just passed. Review your stop time.".into());
            }
            _ => {}
        }
        plan.guard.check(power)?;
        let watch = if let Some(process) = &plan.process {
            let handle = self.host.watch(process)?;
            if !self.host.running(&handle)? {
                return Err("That process ended. Choose a running app.".into());
            }
            Some(handle)
        } else {
            None
        };
        let mut request = self.host.create()?;
        request.set(Requirement::System, true)?;
        let screen = std::mem::take(&mut plan.screen);
        let mut active = Active {
            session: Session { plan, started: now },
            request: Some(request),
            watch,
        };
        active.set_screen(screen)?;
        self.active = Some(active);
        Ok(())
    }

    fn finish(&mut self, reason: String, now: Now) -> Result<(), String> {
        let Some(mut active) = self.active.take() else {
            return Ok(());
        };
        let released = active.release();
        let s = &active.session;
        self.history.push_front(Record {
            started: s.started.wall,
            elapsed: s.elapsed(now),
            screen: s.plan.screen,
            process: s.plan.process.as_ref().map(|p| p.name.clone()),
            reason,
        });
        self.history.truncate(20);
        released
    }

    pub fn poll(&mut self, now: Now, power: Power) -> Result<(), String> {
        let Some(a) = &self.active else {
            return Ok(());
        };
        if a.session.remaining(now) == Some(Duration::ZERO) {
            return self.finish("Time reached".into(), now);
        }
        if let Err(reason) = a.session.plan.guard.check(power) {
            return self.finish(reason, now);
        }
        if let Some(watch) = &a.watch {
            match self.host.running(watch) {
                Ok(true) => {}
                Ok(false) => return self.finish("Selected process ended".into(), now),
                Err(e) => return self.finish(format!("Process check failed: {e}"), now),
            }
        }
        Ok(())
    }

    pub fn apply(&mut self, action: Action, now: Now, power: Power) -> Result<(), String> {
        match action {
            Action::Start(plan) => self.start(plan, now, power),
            Action::Stop => self.finish("Stopped by you".into(), now),
            Action::Extend => {
                let a = self.active.as_mut().ok_or("Session already ended.")?;
                if !a.session.can_extend() {
                    return Err("Only timers can be extended, up to 24 hours in total.".into());
                }
                if let Limit::Timer(d) = &mut a.session.plan.limit {
                    *d += EXTRA;
                }
                Ok(())
            }
            Action::Screen(screen) => self
                .active
                .as_mut()
                .ok_or("Session already ended.")?
                .set_screen(screen),
        }
    }
}

#[cfg(test)]
mod tests;
