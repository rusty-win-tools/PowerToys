use super::{confirmed, field, files, images, requested};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rusty_powertoys_engine::{
    clipboard,
    compose::{self, Separator},
    library::{CAPACITY, Collection, Content, Entry, TEXT_LIMIT},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Weak},
};

#[derive(Default)]
pub struct Clips {
    db: Option<Collection>,
    versions: HashMap<u64, (u64, Weak<Entry>)>,
    serial: u64,
}

fn excerpt(text: &str) -> String {
    let end = text.floor_char_boundary(8192);
    if end < text.len() {
        format!("{}\r\n… (preview shortened)", &text[..end])
    } else {
        text.to_string()
    }
}

fn details(item: &Entry, full: bool) -> Result<Value> {
    match &item.content {
        Content::Image { png, w, h } => {
            let img = clipboard::picture(true, png)?;
            let png = if full {
                STANDARD.encode(png)
            } else {
                images::thumbnail(&img.thumbnail(620, 350).into_rgba8())?
            };
            Ok(json!({"png":png,"info":format!("{w} × {h} px")}))
        }
        Content::Files(items) => {
            if !full {
                return Ok(
                    json!({"text":excerpt(&items.join("\r\n")),"info":format!("{} paths",items.len())}),
                );
            }
            ensure!((1..=256).contains(&items.len()), "Invalid file list.");
            let mut files = Vec::new();
            for value in items {
                let path = Path::new(value);
                let dir = files::check(path, false).is_err();
                files::check(path, dir)?;
                files.push(json!({"path":path,"folder":dir}));
            }
            Ok(json!({"files":files}))
        }
        Content::Text(text) | Content::Snippet(text) => Ok(json!({
            "text":if full {text.to_string()} else {excerpt(text)},
            "info":format!("{} characters",text.chars().count())
        })),
    }
}

impl Clips {
    fn list(&mut self, request: &Value) -> Result<Value> {
        let db = self.db.as_mut().context("Load history first.")?;
        let query = request["query"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let filter = request["filter"].as_u64().unwrap_or(0) as usize;
        ensure!(
            filter <= 5 && query.len() <= 1024,
            "Choose a shorter query and a valid filter."
        );
        db.prune(false)?;
        self.versions
            .retain(|_, (_, entry)| entry.strong_count() != 0);
        let mut items = vec![];
        let mut valid = vec![];
        for entry in db.entries() {
            let (_, version) = self.versions.entry(entry.id).or_insert_with(|| {
                self.serial += 1;
                (self.serial, Arc::downgrade(entry))
            });
            if !version.ptr_eq(&Arc::downgrade(entry)) {
                self.serial += 1;
                self.versions
                    .insert(entry.id, (self.serial, Arc::downgrade(entry)));
            }
            let ticket = self.versions[&entry.id].0;
            valid.push(ticket);
            if entry.matches(filter, &query) {
                items.push(json!({"id":entry.id,"ticket":ticket,"title":entry.title,"subtitle":entry.subtitle,
                    "kind":entry.kind(),"pinned":entry.pinned,"composable":entry.content.text().is_some()}));
            }
        }
        Ok(
            json!({"items":items,"valid":valid,"watching":db.watching(),"days":db.days(),"unreadable":db.unreadable(),
            "separators":Separator::ALL.map(Separator::label)}),
        )
    }

    fn resolve(&self, item: &Value) -> Result<&Arc<Entry>> {
        let id = item["id"].as_u64().context("Choose a copy.")?;
        let entry = self.db.as_ref().context("Load history first.")?.find(id)?;
        let (ticket, expected) = self.versions.get(&id).context("Refresh your selection.")?;
        ensure!(
            item["ticket"] == *ticket && expected.ptr_eq(&Arc::downgrade(entry)),
            "The copy changed. Review it again."
        );
        Ok(entry)
    }

    fn join(&self, request: &Value) -> Result<Value> {
        let selected = request["selected"]
            .as_array()
            .context("Select some clips.")?;
        ensure!(
            (1..=CAPACITY).contains(&selected.len()),
            "Choose 1–200 clips."
        );
        let mut seen = HashSet::new();
        let parts = selected
            .iter()
            .map(|item| {
                let entry = self.resolve(item)?;
                ensure!(seen.insert(entry.id), "Each copy can be used only once.");
                Ok(entry)
            })
            .collect::<Result<Vec<_>>>()?;
        let separator = Separator::ALL
            .into_iter()
            .find(|s| request["separator"] == s.label())
            .context("Choose a separator.")?;
        let (text, _) = compose::combine(&parts, separator, TEXT_LIMIT)?;
        Ok(json!(text))
    }

    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op {
            "clip.close" => {
                self.db = None;
                self.versions.clear();
                return Ok(json!(true));
            }
            "clip.poll" => {
                let db = self.db.as_mut().context("Load private history first.")?;
                if !db.poll()? {
                    return Ok(json!({"watching":db.watching()}));
                }
                return self.list(request);
            }
            "clip.stop" => {
                if let Some(db) = &mut self.db {
                    db.stop();
                }
                return Ok(json!(true));
            }
            _ => requested(request)?,
        }
        if op == "clip.load" && self.db.is_none() {
            self.db = Some(Collection::open(crate::data_dir()?.join("PrivateCopies"))?);
        }
        match op {
            "clip.detail" | "clip.full" => {
                if op == "clip.full" {
                    confirmed(request)?;
                }
                return details(self.resolve(&request["item"])?, op == "clip.full");
            }
            "clip.combine" => return self.join(request),
            "clip.load" | "clip.search" => return self.list(request),
            _ => confirmed(request)?,
        }
        let id = if request["item"].is_null() {
            None
        } else {
            Some(self.resolve(&request["item"])?.id)
        };
        let db = self.db.as_mut().context("Load private history first.")?;
        match op {
            "clip.start" => {
                let hwnd = request["owner"]
                    .as_i64()
                    .context("Choose a window.")?
                    .try_into()?;
                db.start(hwnd)?;
                return Ok(json!(true));
            }
            "clip.save" => db.save_draft(
                id,
                field(request, "title")?.trim(),
                request["body"].as_str().map(str::to_owned),
            )?,
            "clip.pin" => db.pin(id.context("Choose a copy.")?)?,
            "clip.remove" => db.remove(id.context("Choose a copy.")?)?,
            "clip.clear" => db.prune(true)?,
            "clip.retention" => db.set_days(serde_json::from_value(request["days"].clone())?)?,
            _ => bail!("Unknown private history action."),
        }
        self.list(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unopened_library_cannot_monitor_or_copy() {
        let mut clips = Clips::default();
        for op in [
            "clip.load",
            "clip.full",
            "clip.start",
            "clip.poll",
            "clip.clear",
            "clip.save",
        ] {
            assert!(clips.handle(op, &json!({})).is_err());
        }
        assert!(clips.db.is_none());
    }

    #[test]
    fn combined_copy_rejects_an_edited_clip_even_when_the_id_is_reused() -> Result<()> {
        let root = std::env::current_dir()?.join("target");
        std::fs::create_dir_all(&root)?;
        let dir = tempfile::tempdir_in(root)?;
        let mut clips = Clips {
            db: Some(Collection::open(dir.path().to_owned())?),
            ..Default::default()
        };
        let item = clips.handle(
            "clip.save",
            &json!({"requested":true,"confirmed":true,"title":"Example","body":"Hello"}),
        )?["items"][0]
            .clone();
        let selection = json!({"requested":true,"selected":[item],"separator":"New line"});
        assert_eq!(clips.handle("clip.combine", &selection)?, "Hello");
        clips.handle("clip.save",&json!({"requested":true,"confirmed":true,"title":"Example","body":"Changed","item":item}))?;
        assert!(clips.handle("clip.combine", &selection).is_err());
        assert!(!clips.db.as_ref().unwrap().watching());
        Ok(())
    }
}
