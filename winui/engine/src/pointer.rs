use super::{checked_name, confirmed, field, requested};
use anyhow::{Context, Result, bail, ensure};
use rusty_powertoys_engine::{
    gesture::{self, Binding, Point, Settings, Shape, Stroke},
    listener::Listener,
    looks::{Brush, GALLERY, Library},
    overlay,
};
use serde_json::{Value, json};
use std::fs::File;

fn data_lock(name: &str) -> Result<File> {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(crate::data_dir()?.join(name))?;
    lock.try_lock()
        .context("Another toolbox is changing this library.")?;
    Ok(lock)
}

fn stroke(request: &Value) -> Result<Shape> {
    let points: Vec<Point> = serde_json::from_value(request["points"].clone())?;
    ensure!(
        (2..=2048).contains(&points.len()) && points.iter().flatten().all(|n| n.abs() <= 16384.),
        "Draw one stroke on the pad."
    );
    let mut stroke = Stroke::default();
    for p in points {
        stroke.push(p);
    }
    stroke.normalize().map_err(anyhow::Error::msg)
}

fn binding(request: &Value) -> Result<Binding> {
    let item = Binding {
        name: checked_name(request)?,
        app: field(request, "app")?.trim().into(),
        enabled: request["enabled"] == true,
        action: serde_json::from_value(request["action"].clone())?,
        samples: serde_json::from_value(request["samples"].clone())?,
    };
    item.validate().map_err(anyhow::Error::msg)?;
    Ok(item)
}

fn binding_index(settings: &Settings, request: &Value) -> Result<Option<usize>> {
    let index: Option<usize> = serde_json::from_value(request["index"].clone())?;
    ensure!(
        index.is_none_or(|i| i < settings.bindings.len()),
        "Reload the gesture library."
    );
    Ok(index)
}

#[derive(Default)]
pub struct Gestures {
    settings: Option<Settings>,
    revision: u64,
    pending: Option<(Option<usize>, Binding)>,
    listener: Option<Listener>,
}

impl Gestures {
    fn current(&self, request: &Value) -> Result<&Settings> {
        ensure!(
            request["revision"] == self.revision,
            "Reload your gesture library."
        );
        self.settings
            .as_ref()
            .context("Load your gesture library first.")
    }

    fn replace(&mut self, settings: Settings) -> Value {
        self.pending = None;
        self.settings = Some(settings);
        self.revision += 1;
        json!({"settings":self.settings, "revision":self.revision,"apps":gesture::SHORTCUT_APPS,
            "actions":gesture::Action::ALL.map(|action|json!({"id":action,"label":action.label()}))})
    }

    fn save(&mut self, op: &str, request: &Value) -> Result<Value> {
        confirmed(request)?;
        let mut next = self.current(request)?.clone();
        match op {
            "gesture.save" => {
                let (index, draft) = self.pending.take().context("Review the binding first.")?;
                ensure!(
                    index == binding_index(&next, request)? && draft == binding(request)?,
                    "Binding changed. Review it again."
                );
                if let Some(i) = index {
                    next.bindings[i] = draft;
                } else {
                    next.bindings.push(draft);
                }
            }
            "gesture.remove" => {
                let index = binding_index(&next, request)?.context("Select a binding.")?;
                next.bindings.remove(index);
            }
            "gesture.configure" => {
                next.threshold = serde_json::from_value(request["threshold"].clone())?;
                next.trigger = serde_json::from_value(request["trigger"].clone())?;
            }
            _ => bail!("Choose a gesture editor action."),
        }
        let _lock = data_lock("gestures.lock")?;
        let path = crate::data_dir()?.join("gestures.json");
        ensure!(
            Settings::load(&path)? == *self.current(request)?,
            "Another toolbox updated gestures. Reload the list."
        );
        next.save(&path)?;
        Ok(self.replace(next))
    }

    fn start(&mut self, request: &Value) -> Result<Value> {
        requested(request)?;
        confirmed(request)?;
        let settings = self.current(request)?;
        let armed = request["armed"] == true;
        ensure!(
            settings
                .bindings
                .iter()
                .any(|b| b.enabled && (!armed || b.action != gesture::Action::Preview)),
            "Save and enable at least one suitable gesture first."
        );
        ensure!(
            !armed || request["allow_shortcuts"] == true,
            "Review the shortcut actions first."
        );
        let listener = Listener::start(&Default::default(), settings.clone(), armed)?;
        let label = format!(
            "{} · {}",
            settings.trigger.label(),
            if armed {
                "Shortcuts enabled"
            } else {
                "Preview only"
            }
        );
        self.listener = Some(listener);
        Ok(json!({"active":true, "message":label}))
    }

    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op {
            "gesture.stop" => {
                self.listener = None;
                return Ok(json!({"active":false,"message":"Listening stopped."}));
            }
            "gesture.status" => {
                let active = self.listener.as_ref().is_some_and(Listener::running);
                let message = self.listener.as_ref().and_then(|l| l.updates.take());
                if !active {
                    self.listener = None;
                }
                return Ok(json!({"active":active,"message":message}));
            }
            "gesture.match" => {
                let settings = self.current(request)?;
                let app = field(request, "app")?;
                let outcome = settings.recognize(&stroke(request)?, app);
                return Ok(json!({"match":outcome.describe(settings),
                    "action":settings.shortcut(outcome,app,true).map(|a| a.label())}));
            }
            "gesture.sample" => return Ok(json!(stroke(request)?)),
            _ => {}
        }
        ensure!(
            self.listener.is_none(),
            "Stop listening before editing or starting another session."
        );
        match op {
            "gesture.load" => {
                requested(request)?;
                let settings = Settings::load(&crate::data_dir()?.join("gestures.json"))?;
                Ok(self.replace(settings))
            }
            "gesture.review" => {
                let settings = self.current(request)?;
                let draft = binding(request)?;
                let index = binding_index(settings, request)?;
                let warnings = settings.warnings(&draft, index);
                self.pending = Some((index, draft));
                Ok(json!(warnings))
            }
            "gesture.save" | "gesture.remove" | "gesture.configure" => self.save(op, request),
            "gesture.start" => self.start(request),
            _ => bail!("Unknown gesture command."),
        }
    }
}

fn brush(request: &Value) -> Result<Brush> {
    let look = serde_json::from_value(request["look"].clone())?;
    Library::default()
        .add("Preview", look)
        .map_err(anyhow::Error::msg)?;
    Ok(Brush {
        look,
        reduced: request["reduced"] == true,
    })
}

fn render(request: &Value, brush: Brush) -> Result<Value> {
    let points: Vec<Point> = serde_json::from_value(request["points"].clone())?;
    ensure!(
        (1..=120).contains(&points.len()) && points.iter().flatten().all(|v| v.abs() <= 16384.),
        "Use a short path on the preview pad."
    );
    let age = request["age"]
        .as_u64()
        .filter(|n| *n <= 2000)
        .context("Invalid preview time.")?;
    let now = (points.len() - 1) as f64 / 60. + age as f64 / 1000.;
    Ok(json!(overlay::preview(brush, &points, now)))
}

#[derive(Default)]
pub struct Pointer {
    preview: Option<Brush>,
    session: Option<overlay::Session>,
}

impl Pointer {
    fn library(&self, op: &str, request: &Value) -> Result<Value> {
        requested(request)?;
        let dir = crate::data_dir()?;
        let _lock = data_lock("looks.lock")?;
        let mut library = Library::read(&dir).map_err(anyhow::Error::msg)?;
        if op != "pointer.load" {
            confirmed(request)?;
            let name = checked_name(request)?;
            if op == "pointer.add" {
                library
                    .add(&name, brush(request)?.look)
                    .map_err(anyhow::Error::msg)?;
            } else {
                let index = library
                    .0
                    .iter()
                    .position(|entry| entry.name == name && request["look"] == json!(entry.look))
                    .context("The saved effect changed. Reload the list.")?;
                library.0.remove(index);
            }
            library.write(&dir).map_err(anyhow::Error::msg)?;
        }
        Ok(json!(library))
    }

    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op {
            "pointer.gallery" => Ok(json!(
                GALLERY.map(|(name, look)| json!({"name":name,"look":look}))
            )),
            "pointer.load" | "pointer.add" | "pointer.remove" => self.library(op, request),
            "pointer.preview" => {
                let brush = brush(request)?;
                let marks = render(request, brush)?;
                if marks.as_array().is_some_and(|m| !m.is_empty()) {
                    self.preview = Some(brush);
                }
                Ok(marks)
            }
            "pointer.start" => {
                requested(request)?;
                confirmed(request)?;
                let brush = brush(request)?;
                ensure!(
                    self.preview == Some(brush),
                    "Preview this effect before using it on your desktop."
                );
                ensure!(self.session.is_none(), "Stop the current effect first.");
                let seconds = request["seconds"].as_u64().context("Choose a duration.")?;
                ensure!(
                    overlay::DURATIONS.contains(&seconds),
                    "Choose 15, 30, 60 or 120 seconds."
                );
                self.session =
                    Some(overlay::Session::start(brush, seconds).map_err(anyhow::Error::msg)?);
                Ok(json!({"active":true,"message":"Starting desktop effect."}))
            }
            "pointer.status" => {
                let Some(session) = &mut self.session else {
                    return Ok(json!({"active":false,"message":"Desktop effect off."}));
                };
                if let Some(result) = session.finished() {
                    self.session = None;
                    return Ok(
                        json!({"active":false,"message":result.map_err(anyhow::Error::msg)?}),
                    );
                }
                Ok(
                    json!({"active":true,"message":format!("{} · {} · {} s left · {} to stop",session.status(),session.brush.look.effect.name(),session.remaining().0,overlay::SHORTCUT)}),
                )
            }
            "pointer.stop" => {
                self.session = None;
                Ok(json!({"active":false,"message":"Desktop effect off."}))
            }
            _ => bail!("Unknown pointer action."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gesture_matching_is_preview_only_and_edit_requires_review() -> Result<()> {
        let mut gestures = Gestures::default();
        let sample = json!({"points":[[0,0],[50,40],[100,0]]});
        let draft = json!({"revision":1,"name":"Test","app":"notepad.exe","enabled":true,"action":"Find","samples":[stroke(&sample)?]});
        let mut settings = Settings::default();
        settings.bindings.push(binding(&draft)?);
        gestures.replace(settings);
        assert!(gestures.handle("gesture.start", &draft).is_err());
        let matched = gestures.handle(
            "gesture.match",
            &json!({"revision":1,"app":"notepad.exe","points":[[200,100],[300,180],[400,100]]}),
        )?;
        assert!(matched["action"].as_str().unwrap().contains("Find"));
        assert!(gestures.listener.is_none());
        let mut edit = draft.clone();
        edit["confirmed"] = json!(true);
        assert!(gestures.handle("gesture.save", &edit).is_err());
        assert!(
            gestures
                .handle("gesture.sample", &json!({"points":[[0,0],[1,1]]}))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn preview_shapes_expire_without_loading_the_desktop() -> Result<()> {
        let mut pointer = Pointer::default();
        let mut draft = json!({"look":GALLERY[1].1,"points":[[10,20],[32,50]],"age":0,"confirmed":true,"requested":true,"seconds":15});
        assert!(pointer.handle("pointer.start", &draft).is_err());
        assert!(
            !pointer
                .handle("pointer.preview", &draft)?
                .as_array()
                .unwrap()
                .is_empty()
        );
        draft["age"] = json!(1500);
        assert_eq!(pointer.handle("pointer.preview", &draft)?, json!([]));
        draft["look"]["size"] = json!(10);
        assert!(pointer.handle("pointer.preview", &draft).is_err());
        assert!(pointer.session.is_none());
        Ok(())
    }
}
