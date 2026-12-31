use super::{Tool, checked_name, confirmed, field, requested};
use anyhow::{Context, Result, bail, ensure};
use chrono::Local;
use rusty_powertoys_engine::{
    clipboard, platform,
    session::{self, Action, Guard, Limit, Now, Plan, Process},
    smart,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{ErrorKind, Read},
    sync::{
        Arc, Mutex,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

pub fn named<T: Serialize + DeserializeOwned>(
    file: &str,
    private: bool,
    change: impl FnOnce(&mut BTreeMap<String, T>) -> Result<bool>,
) -> Result<BTreeMap<String, T>> {
    let dir = crate::data_dir()?;
    let path = dir.join(file);
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_added_extension("lock"))?;
    lock.try_lock()
        .context("Data is open in another toolbox. Try again.")?;
    let mut items = match File::open(&path) {
        Ok(file) => {
            let mut bytes = vec![];
            file.take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= 4 * 1024 * 1024, "Profile data too large.");
            if private {
                bytes = clipboard::protect(&bytes, false)?;
            }
            serde_json::from_slice(&bytes)
                .context("Could not read saved items; the file was not changed.")?
        }
        Err(e) if e.kind() == ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e.into()),
    };
    if change(&mut items)? {
        ensure!(items.len() <= 64, "Remove a saved item first. Limit: 64.");
        let mut bytes = serde_json::to_vec(&items)?;
        if private {
            bytes = clipboard::protect(&bytes, true)?;
        }
        ensure!(
            bytes.len() <= 4 * 1024 * 1024,
            "Keep saved data under 4 MiB."
        );
        crate::store::save(&path, bytes)?;
    }
    Ok(items)
}

pub fn add_unique<T>(items: &mut BTreeMap<String, T>, name: String, value: T) -> Result<bool> {
    ensure!(
        !items
            .keys()
            .any(|item| item.to_lowercase() == name.to_lowercase()),
        "That name is taken. Choose another."
    );
    items.insert(name, value);
    Ok(true)
}

pub fn remove<T>(items: &mut BTreeMap<String, T>, request: &Value) -> Result<bool> {
    confirmed(request)?;
    items
        .remove(&checked_name(request)?)
        .context("That item has changed. Reload the list.")?;
    Ok(true)
}

fn set_members(request: &Value) -> Result<Vec<Tool>> {
    let list: Vec<Tool> = serde_json::from_value(request["members"].clone())?;
    ensure!(
        (1..=12).contains(&list.len())
            && !list.contains(&Tool::Sets)
            && list.iter().collect::<BTreeSet<_>>().len() == list.len(),
        "Choose between one and twelve distinct tools."
    );
    Ok(list)
}

fn sets(op: &str, request: &Value) -> Result<Value> {
    let items = named::<Vec<Tool>>("tool-sets.json", false, |items| match op {
        "set.list" => Ok(false),
        "set.add" => {
            confirmed(request)?;
            add_unique(items, checked_name(request)?, set_members(request)?)
        }
        "set.delete" | "set.replace" => {
            confirmed(request)?;
            let name = checked_name(request)?;
            let previous = items.get_mut(&name).context("Reload your saved sets.")?;
            ensure!(
                request["previous"] == json!(previous),
                "The saved set changed. Load it again."
            );
            if op == "set.delete" {
                items.remove(&name);
            } else {
                *previous = set_members(request)?;
            }
            Ok(true)
        }
        _ => bail!("Unknown set action."),
    })?;
    for list in items.values() {
        set_members(&json!({"members":list}))?;
    }
    Ok(json!(items))
}

fn paste_text(request: &Value) -> Result<&str> {
    let text = field(request, "text")?;
    ensure!(
        !text.trim().is_empty() && text.len() <= 1024 * 1024 && !text.contains('\0'),
        "Use non-empty text up to 1 MiB."
    );
    Ok(text)
}

fn paste(op: &str, request: &Value) -> Result<Value> {
    if op == "paste.preview" {
        let index: usize = serde_json::from_value(request["destination"].clone())?;
        let target = *smart::Destination::ALL
            .get(index)
            .context("Choose a destination.")?;
        let result = smart::prepare(paste_text(request)?, target)?;
        return Ok(
            json!({"plain":result.plain,"html":result.html,"tables":result.tables_only,"target":target.label()}),
        );
    }
    bail!("Unknown paste command.")
}

#[derive(Default)]
struct Focus {
    durations: Vec<Duration>,
    index: usize,
    until: Option<Instant>,
    paused: Option<Duration>,
}
impl Focus {
    fn step(&mut self, now: Instant) {
        while let Some(until) = self.until.filter(|deadline| *deadline <= now) {
            self.index += 1;
            self.until = self.durations.get(self.index).map(|span| until + *span);
        }
    }
    fn handle(&mut self, op: &str, request: &Value, now: Instant) -> Result<Value> {
        self.step(now);
        match op {
            "focus.start" => {
                ensure!(
                    self.until.is_none() && self.paused.is_none(),
                    "Finish or stop your current blocks first."
                );
                let minutes = |key: &str| {
                    request[key]
                        .as_u64()
                        .filter(|v| (1..=180).contains(v))
                        .with_context(|| format!("Set {key} to 1–180 minutes."))
                };
                let work = Duration::from_secs(minutes("work")? * 60);
                let rest = Duration::from_secs(minutes("rest")? * 60);
                let rounds = request["rounds"]
                    .as_u64()
                    .filter(|v| (1..=12).contains(v))
                    .context("Choose 1–12 rounds.")?;
                self.durations = (0..rounds * 2 - 1)
                    .map(|step| if step % 2 == 0 { work } else { rest })
                    .collect();
                self.index = 0;
                self.until = Some(now + work);
            }
            "focus.pause" => {
                self.paused = Some(
                    self.until
                        .take()
                        .context("No running timer.")?
                        .saturating_duration_since(now),
                );
            }
            "focus.resume" => {
                self.until = Some(now + self.paused.take().context("The timer is not paused.")?);
            }
            "focus.skip" => {
                ensure!(
                    self.until.is_some() || self.paused.is_some(),
                    "No active block."
                );
                self.paused = None;
                self.until = Some(now);
                self.step(now);
            }
            "focus.stop" => *self = Self::default(),
            "focus.status" => {}
            _ => bail!("Unknown timer action."),
        }
        let remaining = self
            .paused
            .or_else(|| self.until.map(|d| d.saturating_duration_since(now)));
        let kind = if remaining.is_none() {
            if self.durations.is_empty() {
                "Ready"
            } else {
                "Complete"
            }
        } else if self.index.is_multiple_of(2) {
            "Focus"
        } else {
            "Rest"
        };
        Ok(
            json!({"kind":kind,"running":self.until.is_some(),"paused":self.paused.is_some(),"step":self.index,
            "total":self.durations.len(),"remaining":remaining.unwrap_or_default().as_secs_f64().ceil() as u64,
            "duration":self.durations.get(self.index).map_or(0,Duration::as_secs)}),
        )
    }
}

type PowerEngine = session::Engine<platform::Windows>;

struct Hold {
    engine: Arc<Mutex<PowerEngine>>,
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Hold {
    fn start(plan: Plan) -> Result<Self> {
        let mut engine = PowerEngine::new(platform::Windows);
        engine
            .apply(Action::Start(plan), Now::read(), platform::power())
            .map_err(anyhow::Error::msg)?;
        let engine = Arc::new(Mutex::new(engine));
        let state = Arc::clone(&engine);
        let (stop, receiver) = mpsc::channel();
        // Expiry and power guards must not wait on the UI or a long-running tool command.
        let worker = thread::Builder::new()
            .name("Awake deadline".into())
            .spawn(move || {
                while receiver.recv_timeout(Duration::from_secs(1))
                    == Err(RecvTimeoutError::Timeout)
                {
                    let Ok(mut engine) = state.lock() else {
                        break;
                    };
                    if engine.poll(Now::read(), platform::power()).is_err()
                        || engine.current().is_none()
                    {
                        break;
                    }
                }
            })?;
        Ok(Self {
            engine,
            stop,
            worker: Some(worker),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, PowerEngine>> {
        self.engine.lock().map_err(|_| {
            anyhow::anyhow!("Power session unavailable. Close the toolbox to release the hold.")
        })
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
pub struct Workflow {
    focus: Focus,
    hold: Option<Hold>,
    processes: Vec<Process>,
    generation: u64,
}

impl Workflow {
    fn plan(&self, request: &Value) -> Result<Plan> {
        confirmed(request)?;
        let limit = match field(request, "mode")? {
            "Timer" => Limit::minutes(field(request, "minutes")?).map_err(anyhow::Error::msg)?,
            "Until" => Limit::Until(
                session::next_time(&Local, Now::read().wall, field(request, "until")?)
                    .map_err(anyhow::Error::msg)?,
            ),
            "Manual" => Limit::Manual,
            _ => bail!("Choose a stop mode."),
        };
        let guard = match field(request, "guard")? {
            "Plugged in" => Guard::PluggedIn,
            "Battery reserve" => Guard::Reserve(
                request["reserve"]
                    .as_u64()
                    .filter(|v| (5..=95).contains(v))
                    .context("Choose a 5–95% reserve.")? as u8,
            ),
            "None" => Guard::Off,
            _ => bail!("Choose a power rule."),
        };
        let process = if request["process"].is_null() {
            None
        } else {
            ensure!(
                request["generation"] == self.generation,
                "Refresh running apps first."
            );
            let index: usize = serde_json::from_value(request["process"].clone())?;
            Some(
                self.processes
                    .get(index)
                    .context("Choose a listed app.")?
                    .clone(),
            )
        };
        Ok(Plan {
            screen: request["screen"] == true,
            guard,
            limit,
            process,
        })
    }

    fn power(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op {
            "awake.apps" => {
                requested(request)?;
                self.processes = platform::processes()?;
                self.generation += 1;
                let names = self
                    .processes
                    .iter()
                    .map(|p| format!("{} · PID {}", p.name, p.pid))
                    .collect::<Vec<_>>();
                return Ok(json!({"apps":names,"generation":self.generation}));
            }
            "awake.clear" => {
                self.processes.clear();
                self.generation += 1;
                return Ok(json!(true));
            }
            "awake.start" => {
                let plan = self.plan(request)?;
                if let Some(hold) = &self.hold {
                    ensure!(
                        hold.lock()?.current().is_none(),
                        "Stop the current hold first."
                    );
                }
                self.hold = Some(Hold::start(plan)?);
            }
            "awake.extend" | "awake.screen" | "awake.stop" => {
                confirmed(request)?;
                let action = match op {
                    "awake.extend" => Action::Extend,
                    "awake.screen" => Action::Screen(request["screen"] == true),
                    _ => Action::Stop,
                };
                self.hold
                    .as_ref()
                    .context("No active hold.")?
                    .lock()?
                    .apply(action, Now::read(), platform::power())
                    .map_err(anyhow::Error::msg)?;
            }
            "awake.status" => {}
            _ => bail!("Unknown hold action."),
        }
        let Some(hold) = &self.hold else {
            return Ok(json!({"active":false,"status":"Idle"}));
        };
        let engine = hold.lock()?;
        if let Some(s) = engine.current() {
            let now = Now::read();
            Ok(
                json!({"active":true,"elapsed":s.elapsed(now).as_secs(),"remaining":s.remaining(now).map(|d|d.as_secs()),
                "extend":s.can_extend(),"screen":s.plan.screen,"process":s.plan.process.as_ref().map(|p|&p.name)}),
            )
        } else {
            let status = engine.history.front().map_or("Stopped", |r| &r.reason);
            Ok(json!({"active":false,"status":status}))
        }
    }

    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op.split_once('.').map(|s| s.0) {
            Some("paste") => paste(op, request),
            Some("set") => sets(op, request),
            Some("focus") => self.focus.handle(op, request, Instant::now()),
            Some("awake") => self.power(op, request),
            _ => bail!("Unknown workflow action."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_pause_and_catch_up_track_actual_elapsed_time() -> Result<()> {
        let mut focus = Focus::default();
        let t = Instant::now();
        focus.handle("focus.start", &json!({"work":2,"rest":1,"rounds":2}), t)?;
        let at = |seconds| t + Duration::from_secs(seconds);
        assert_eq!(
            focus.handle("focus.pause", &Value::Null, at(30))?["remaining"],
            90
        );
        assert_eq!(
            focus.handle("focus.resume", &Value::Null, at(200))?["remaining"],
            90
        );
        assert_eq!(
            focus.handle("focus.status", &Value::Null, at(315))?["kind"],
            "Rest"
        );
        assert_eq!(
            focus.handle("focus.status", &Value::Null, at(470))?["kind"],
            "Complete"
        );
        Ok(())
    }
    #[test]
    fn choices_and_consent_are_checked_before_any_external_actions() {
        let mut workflow = Workflow::default();
        for op in [
            "awake.start",
            "awake.apps",
            "awake.screen",
            "paste.list",
            "paste.add",
        ] {
            assert!(workflow.handle(op, &json!({})).is_err());
        }
        assert!(
            workflow
                .plan(&json!({"confirmed":true,"mode":"Timer","minutes":"0"}))
                .is_err()
        );
        assert!(set_members(&json!({"members":["board","board"]})).is_err());
        assert!(set_members(&json!({"members":["sets"]})).is_err());
        let prepared = paste(
            "paste.preview",
            &json!({"text":"**hello**","destination":1}),
        )
        .unwrap();
        assert!(
            prepared["html"]
                .as_str()
                .unwrap()
                .contains("<strong>hello</strong>")
        );
    }
}
