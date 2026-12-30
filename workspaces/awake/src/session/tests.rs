use super::*;
use Requirement::{Display, System};
use chrono::FixedOffset;
use std::{cell::Cell, cell::RefCell, rc::Rc};

#[derive(Default)]
struct Fake {
    calls: RefCell<Vec<(Requirement, bool)>>,
    fail: Cell<Option<(Requirement, bool)>>,
    ended: Cell<bool>,
    inaccessible: Cell<bool>,
    closed: Cell<usize>,
}

struct TestRequest(Rc<Fake>);

impl Request for TestRequest {
    fn set(&mut self, what: Requirement, enable: bool) -> Result<(), String> {
        let call = (what, enable);
        self.0.calls.borrow_mut().push(call);
        if self.0.fail.get() == Some(call) {
            return Err("Request rejected".into());
        }
        Ok(())
    }
}

impl Drop for TestRequest {
    fn drop(&mut self) {
        self.0.closed.set(self.0.closed.get() + 1);
    }
}

impl Host for Rc<Fake> {
    type Request = TestRequest;
    type Watch = ();
    fn create(&self) -> Result<Self::Request, String> {
        Ok(TestRequest(self.clone()))
    }
    fn watch(&self, process: &Process) -> Result<(), String> {
        if process.created != 42 {
            return Err("Process replaced".into());
        }
        Ok(())
    }
    fn running(&self, _: &()) -> Result<bool, String> {
        if self.inaccessible.get() {
            return Err("Unavailable".into());
        }
        Ok(!self.ended.get())
    }
}

fn now() -> Now {
    Now {
        wall: Utc.with_ymd_and_hms(2026, 12, 31, 18, 25, 0).unwrap(),
        tick: Instant::now(),
    }
}

fn later(t: Now, seconds: u64) -> Now {
    let d = Duration::from_secs(seconds);
    Now {
        wall: t.wall + d,
        tick: t.tick + d,
    }
}

fn manual() -> Plan {
    Plan {
        screen: false,
        limit: Limit::Manual,
        guard: Guard::Off,
        process: None,
    }
}

#[test]
fn timers_ignore_wall_clock_changes_and_release_at_extended_deadline() {
    let host = Rc::new(Fake::default());
    let mut engine = Engine::new(host.clone());
    let t = now();
    let power = Power::default();
    let plan = Plan {
        limit: Limit::minutes("1").unwrap(),
        ..manual()
    };
    engine.apply(Action::Start(plan), t, power).unwrap();
    let adjusted = Now {
        wall: later(t, 86_400).wall,
        ..later(t, 50)
    };
    engine.poll(adjusted, power).unwrap();
    assert_eq!(
        engine.current().unwrap().remaining(adjusted),
        Some(Duration::from_secs(10))
    );
    engine.apply(Action::Extend, adjusted, power).unwrap();
    engine.poll(later(t, 959), power).unwrap();
    assert!(engine.current().is_some());
    engine.poll(later(t, 960), power).unwrap();
    assert!(engine.current().is_none());
    assert_eq!(engine.history[0].elapsed, Duration::from_secs(960));
    assert_eq!(*host.calls.borrow(), [(System, true), (System, false)]);
    assert_eq!(host.closed.get(), 1);
}

#[test]
fn rejects_out_of_bounds_times_and_limits_extension() {
    for input in ["", "-1", "0", "1.5", "1441", "a"] {
        assert!(Limit::minutes(input).is_err());
    }
    for input in ["24:00", "13:60", "02:3", "3", "0-:30", "10:00:00"] {
        assert!(next_time(&Utc, now().wall, input).is_err());
    }
    let mut engine = Engine::new(Rc::new(Fake::default()));
    let plan = Plan {
        limit: Limit::minutes("1440").unwrap(),
        ..manual()
    };
    engine
        .apply(Action::Start(plan), now(), Power::default())
        .unwrap();
    assert!(
        engine
            .apply(Action::Extend, now(), Power::default())
            .is_err()
    );
    assert_eq!(engine.current().unwrap().total(), Some(MAX_TIMER));
}

#[test]
fn until_rolls_to_next_local_day_once_but_never_renews_a_stale_request() {
    let t = now();
    let local = FixedOffset::east_opt(5 * 3600 + 1800).unwrap();
    let at = next_time(&local, t.wall, "00:05").unwrap();
    assert_eq!(at, later(t, 600).wall);
    assert_eq!(
        next_time(&local, t.wall, "23:55").unwrap(),
        later(t, 86400).wall
    );
    let plan = Plan {
        limit: Limit::Until(at),
        ..manual()
    };
    let host = Rc::new(Fake::default());
    let mut engine = Engine::new(host.clone());
    let power = Power::default();
    assert!(
        engine
            .apply(Action::Start(plan.clone()), later(t, 600), power)
            .is_err()
    );
    assert!(host.calls.borrow().is_empty());
    engine.apply(Action::Start(plan.clone()), t, power).unwrap();
    engine.poll(Now { wall: at, ..t }, power).unwrap();
    assert!(engine.current().is_none());
    engine.apply(Action::Start(plan), t, power).unwrap();
    engine
        .poll(
            Now {
                wall: t.wall,
                ..later(t, 600)
            },
            power,
        )
        .unwrap();
    assert!(engine.current().is_none());
    assert_eq!(host.closed.get(), 2);
}

#[test]
fn display_failure_unwinds_partial_start_and_release_attempts_both_requests() {
    let host = Rc::new(Fake::default());
    let mut engine = Engine::new(host.clone());
    let power = Power::default();
    let plan = Plan {
        screen: true,
        ..manual()
    };
    host.fail.set(Some((Display, true)));
    assert!(
        engine
            .apply(Action::Start(plan.clone()), now(), power)
            .is_err()
    );
    assert!(engine.current().is_none());
    assert_eq!(
        *host.calls.borrow(),
        [(System, true), (Display, true), (System, false)]
    );
    assert_eq!(host.closed.get(), 1);
    host.calls.borrow_mut().clear();
    host.fail.set(Some((Display, false)));
    engine.apply(Action::Start(plan), now(), power).unwrap();
    assert!(engine.apply(Action::Stop, now(), power).is_err());
    assert_eq!(
        *host.calls.borrow(),
        [
            (System, true),
            (Display, true),
            (Display, false),
            (System, false)
        ]
    );
    assert_eq!(host.closed.get(), 2);
}

#[test]
fn manual_hold_is_single_instance_and_worker_exit_releases_once() {
    let host = Rc::new(Fake::default());
    let mut engine = Engine::new(host.clone());
    let power = Power::default();
    let t = now();
    engine.apply(Action::Start(manual()), t, power).unwrap();
    assert!(engine.apply(Action::Start(manual()), t, power).is_err());
    engine.apply(Action::Screen(true), t, power).unwrap();
    engine.apply(Action::Screen(true), t, power).unwrap();
    engine.poll(later(t, 100_000), power).unwrap();
    assert!(engine.current().unwrap().plan.screen);
    drop(engine);
    assert_eq!(
        *host.calls.borrow(),
        [
            (System, true),
            (Display, true),
            (Display, false),
            (System, false)
        ]
    );
    assert_eq!(host.closed.get(), 1);
}

#[test]
fn process_must_be_the_selected_live_instance_and_checks_fail_closed() {
    let host = Rc::new(Fake::default());
    let mut engine = Engine::new(host.clone());
    let power = Power::default();
    let t = now();
    let plan = |created| Plan {
        process: Some(Process {
            name: "Example".into(),
            pid: 5,
            created,
        }),
        ..manual()
    };
    assert!(engine.apply(Action::Start(plan(21)), t, power).is_err());
    host.ended.set(true);
    assert!(engine.apply(Action::Start(plan(42)), t, power).is_err());
    assert!(host.calls.borrow().is_empty());
    for fail in [false, true] {
        host.ended.set(false);
        engine.apply(Action::Start(plan(42)), t, power).unwrap();
        host.ended.set(!fail);
        host.inaccessible.set(fail);
        engine.poll(later(t, 1), power).unwrap();
        assert!(engine.current().is_none());
    }
    assert_eq!(host.closed.get(), 2);
}

#[test]
fn battery_guard_blocks_start_and_stops_at_threshold_or_unknown_status() {
    let host = Rc::new(Fake::default());
    let mut engine = Engine::new(host.clone());
    let battery = Power {
        plugged: Some(false),
        percent: Some(20),
    };
    let ac = Power {
        plugged: Some(true),
        ..battery
    };
    let plan = Plan {
        guard: Guard::Reserve(20),
        ..manual()
    };
    let t = now();
    assert!(
        engine
            .apply(Action::Start(plan.clone()), t, battery)
            .is_err()
    );
    assert!(host.calls.borrow().is_empty());
    for event in [
        battery,
        Power::default(),
        Power {
            percent: None,
            ..battery
        },
    ] {
        engine.apply(Action::Start(plan.clone()), t, ac).unwrap();
        engine
            .poll(
                t,
                Power {
                    percent: Some(21),
                    ..battery
                },
            )
            .unwrap();
        assert!(engine.current().is_some());
        engine.poll(t, event).unwrap();
        assert!(engine.current().is_none());
    }
    let plugged_in = Plan {
        guard: Guard::PluggedIn,
        ..manual()
    };
    engine.apply(Action::Start(plugged_in), t, ac).unwrap();
    engine
        .poll(
            t,
            Power {
                percent: Some(99),
                ..battery
            },
        )
        .unwrap();
    assert_eq!(host.closed.get(), 4);
}
