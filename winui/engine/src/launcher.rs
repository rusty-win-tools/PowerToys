use super::{Tool, confirmed, field, requested, workflow};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct LaunchOptions {
    recent: Vec<Tool>,
    remember: bool,
    bindings: BTreeMap<char, Tool>,
}

impl LaunchOptions {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.recent.len() <= 12
                && self.recent.iter().collect::<BTreeSet<_>>().len() == self.recent.len()
                && (self.remember || self.recent.is_empty()),
            "The saved recent-tools list is invalid."
        );
        ensure!(
            self.bindings
                .keys()
                .all(|k| k.is_ascii_digit() || k.is_ascii_uppercase())
                && self.bindings.values().collect::<BTreeSet<_>>().len() == self.bindings.len(),
            "The saved shortcuts are invalid."
        );
        Ok(())
    }
    fn change(&mut self, op: &str, request: &Value) -> Result<()> {
        self.validate()?;
        let tool = || -> Result<Tool> { Ok(serde_json::from_value(request["tool"].clone())?) };
        match op {
            "launcher.load" => {}
            "launcher.recent" => {
                confirmed(request)?;
                self.remember = request["remember"]
                    .as_bool()
                    .context("Choose whether to remember tool names.")?;
                self.recent.clear();
            }
            "launcher.used" => {
                if self.remember {
                    let id = tool()?;
                    self.recent.retain(|t| *t != id);
                    self.recent.insert(0, id);
                    self.recent.truncate(12);
                }
            }
            "launcher.assign" => {
                confirmed(request)?;
                let id = tool()?;
                let input = field(request, "key")?;
                if !input.is_empty() {
                    let key = input.chars().next().context("Choose a shortcut.")?;
                    ensure!(
                        input.len() == 1 && (key.is_ascii_uppercase() || key.is_ascii_digit()),
                        "Choose a single A–Z or 0–9."
                    );
                    ensure!(
                        self.bindings.get(&key).is_none_or(|other| *other == id),
                        "That shortcut is already assigned."
                    );
                    self.bindings.insert(key, id);
                }
                self.bindings
                    .retain(|key, t| *t != id || input.starts_with(*key));
            }
            _ => bail!("Unknown launcher action."),
        }
        self.validate()
    }
}

pub fn handle(op: &str, request: &Value) -> Result<Value> {
    requested(request)?;
    let mut options = LaunchOptions::default();
    workflow::named::<LaunchOptions>("dashboard.json", false, |items| {
        let current = items.get("toolbox").cloned().unwrap_or_default();
        options = current.clone();
        options.change(op, request)?;
        if options != current {
            items.insert("toolbox".into(), options.clone());
            Ok(true)
        } else {
            Ok(false)
        }
    })?;
    Ok(json!(options))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recent_names_require_consent_and_keys_cannot_displace_another_tool() -> Result<()> {
        let mut prefs = LaunchOptions::default();
        let key = json!({"key":"T","tool":"bench","confirmed":true});
        prefs.change("launcher.used", &key)?;
        assert!(prefs.recent.is_empty());
        prefs.change(
            "launcher.recent",
            &json!({"remember":true,"confirmed":true}),
        )?;
        for _ in 0..2 {
            prefs.change("launcher.used", &key)?;
        }
        assert!(prefs.recent == [Tool::Bench]);
        prefs.change("launcher.assign", &key)?;
        assert!(
            prefs
                .change(
                    "launcher.assign",
                    &json!({"key":"T","tool":"board","confirmed":true})
                )
                .is_err()
        );
        assert!(prefs.bindings.get(&'T') == Some(&Tool::Bench));
        prefs.change(
            "launcher.recent",
            &json!({"remember":false,"confirmed":true}),
        )?;
        assert!(prefs.recent.is_empty());
        Ok(())
    }
}
