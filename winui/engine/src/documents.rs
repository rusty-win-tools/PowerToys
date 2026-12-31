use super::{confirmed, field, files, requested};
use anyhow::{Context, Result, bail, ensure};
use chrono::Local;
use rusty_powertoys_engine::{local, win};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    path::PathBuf,
    process::{Command, Stdio},
};

const LIMIT: usize = 512 * 1024;

fn source(request: &Value) -> Result<String> {
    let text = field(request, "text")?;
    ensure!(
        text.len() <= LIMIT && !text.contains('\0'),
        "Use plain text up to 512 KiB."
    );
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

#[derive(Default)]
struct Review {
    rows: Vec<(String, String)>,
    warnings: Vec<String>,
}

impl Review {
    fn filtered(self, query: &str) -> Value {
        let query = query.to_lowercase();
        let mut listing = String::new();
        let mut count = 0;
        let total = self.rows.len() + self.warnings.len();
        let lines = self
            .warnings
            .into_iter()
            .map(|text| format!("⚠  {text}"))
            .chain(
                self.rows
                    .into_iter()
                    .map(|(key, value)| format!("{key}    {value}")),
            );
        for line in lines {
            if !query.is_empty() && !line.to_lowercase().contains(&query) {
                continue;
            }
            if listing.len() + line.len() > 4 * 1024 * 1024 {
                listing.push_str("… Review truncated. Filter the results or split the file.");
                break;
            }
            listing.push_str(&line);
            listing.push('\n');
            count += 1;
        }
        json!({"text":listing,"info":format!("{count} shown · {total} entries and warnings")})
    }
}

fn hosts(text: &str) -> Review {
    let mut review = Review::default();
    let mut seen = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        let n = n + 1;
        let mut parts = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace();
        let Some(addr) = parts.next() else {
            continue;
        };
        let Ok(ip) = addr.parse::<IpAddr>() else {
            review
                .warnings
                .push(format!("Line {n}: invalid address {addr}"));
            continue;
        };
        if parts.clone().next().is_none() {
            review.warnings.push(format!("Line {n}: no alias"));
        }
        for alias in parts {
            let host = alias.to_ascii_lowercase();
            if host.len() > 253
                || host.split('.').any(|part| {
                    part.is_empty()
                        || part.len() > 63
                        || part.starts_with('-')
                        || part.ends_with('-')
                        || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                review
                    .warnings
                    .push(format!("Line {n}: check host name {host}"));
            }
            if let Some(prior) = seen.insert((host.clone(), ip.is_ipv6()), ip) {
                let issue = if ip == prior {
                    "duplicate"
                } else {
                    "conflicting address"
                };
                review
                    .warnings
                    .push(format!("Line {n}: {issue} for {host} (earlier {prior})"));
            }
            review.rows.push((host, ip.to_string()));
        }
    }
    review
}

fn registry(text: &str) -> Review {
    let mut review = Review::default();
    let mut key = None;
    let mut continued = false;
    let mut expanded = 0;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let n = n + 1;
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if continued {
            if let Some((_, v)) = review.rows.last_mut() {
                v.push(' ');
                v.push_str(line.trim_end_matches('\\'));
            }
            continued = line.ends_with('\\');
            continue;
        }
        if matches!(line, "Windows Registry Editor Version 5.00" | "REGEDIT4") {
            continue;
        }
        if let Some(entry) = line.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            let name = entry.trim_start_matches('-');
            let deletion = entry.starts_with('-');
            if !name.starts_with("HKEY_") {
                review.warnings.push(format!("Line {n}: check key name"));
            }
            if deletion {
                review.warnings.push(format!("Deletes key {name}"));
            }
            key = (!deletion).then_some(name);
            review.rows.push((
                name.into(),
                if deletion { "DELETE KEY" } else { "Key" }.into(),
            ));
            continue;
        }
        let pair = line
            .strip_prefix("@=")
            .map(|v| ("(Default)", v))
            .or_else(|| line.strip_prefix('"')?.split_once("\"="));
        let (Some(path), Some((name, value))) = (key, pair) else {
            review
                .warnings
                .push(format!("Line {n}: unrecognized entry or missing key"));
            continue;
        };
        expanded += path.len();
        if expanded > 4 * 1024 * 1024 {
            review.warnings.push(format!(
                "Line {n}: split this file to review remaining values."
            ));
            break;
        }
        let value = value.trim();
        let parsed = if value == "-" {
            review
                .warnings
                .push(format!("Deletes value {name} in {path}"));
            "DELETE VALUE".to_owned()
        } else if let Some(dword) = value.strip_prefix("dword:") {
            match u32::from_str_radix(dword, 16) {
                Ok(number) => format!("DWORD  {number}  (0x{dword})"),
                Err(_) => {
                    review.warnings.push(format!("Line {n}: invalid DWORD"));
                    value.to_owned()
                }
            }
        } else {
            value.trim_end_matches('\\').to_owned()
        };
        continued = value.ends_with('\\');
        review.rows.push((format!("{path}  /  {name}"), parsed));
    }
    if continued {
        review.warnings.push("Incomplete final value".into());
    }
    review
}

fn render(text: &str, request: &Value) -> Result<Value> {
    let title = field(request, "title")?;
    let author = field(request, "author")?;
    ensure!(
        title.chars().count() <= 120 && author.chars().count() <= 80,
        "Use a shorter title and author."
    );
    let now = Local::now();
    let date = now.format("%Y-%m-%d").to_string();
    let time = now.format("%H:%M").to_string();
    let mut rest = text;
    let mut output = String::new();
    while let Some((before, tail)) = rest.split_once("{{") {
        output.push_str(before);
        let Some((key, next)) = tail.split_once("}}") else {
            output.push_str("{{");
            rest = tail;
            break;
        };
        match key.trim() {
            "title" => output.push_str(title),
            "author" => output.push_str(author),
            "date" => output.push_str(&date),
            "time" => output.push_str(&time),
            _ => {
                output.push_str("{{");
                output.push_str(key);
                output.push_str("}}");
            }
        }
        ensure!(
            output.len() <= 4 * 1024 * 1024,
            "Template expands beyond 4 MiB."
        );
        rest = next;
    }
    output.push_str(rest);
    Ok(json!({"info":format!("{} bytes · local time",output.len()),"text":output}))
}

fn variables(text: &str) -> Result<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    for (line, item) in text.lines().enumerate() {
        let n = line + 1;
        if item.trim().is_empty() || item.trim_start().starts_with('#') {
            continue;
        }
        let (name, value) = item
            .split_once('=')
            .with_context(|| format!("Line {n}: use NAME=value."))?;
        let name = name.trim().to_ascii_uppercase();
        ensure!(
            !name.is_empty()
                && !name.as_bytes()[0].is_ascii_digit()
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !value.contains('\0')
                && value.encode_utf16().count() <= 32767,
            "Line {n}: invalid name or value."
        );
        ensure!(
            values.insert(name.clone(), value.to_owned()).is_none(),
            "Duplicate variable: {name}."
        );
    }
    ensure!(!values.is_empty(), "Enter at least one variable.");
    Ok(values)
}

fn lookup(request: &Value) -> Result<Value> {
    requested(request)?;
    let name = field(request, "command")?.trim();
    if !name.is_empty() {
        win::check_name(name)?;
    }
    let mut review = Review::default();
    let mut seen = BTreeSet::new();
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path).take(256) {
        let label = dir.to_string_lossy().into_owned();
        let status = if !seen.insert(label.to_lowercase()) {
            "Duplicate".into()
        } else if local::drive(&dir).is_err() {
            "Relative or network path skipped".into()
        } else if files::check(&dir, true).is_err() {
            "Not accessible or not local".into()
        } else if name.is_empty() {
            "OK".into()
        } else {
            let matches = ["", ".exe", ".com", ".bat", ".cmd", ".ps1"]
                .iter()
                .map(|suffix| format!("{name}{suffix}"))
                .filter(|file| files::check(&dir.join(file), false).is_ok())
                .collect::<Vec<_>>();
            if matches.is_empty() {
                "—".into()
            } else {
                matches.join(", ")
            }
        };
        review.rows.push((label, status));
    }
    Ok(review.filtered(request["query"].as_str().unwrap_or_default()))
}

#[derive(Default)]
pub struct Documents {
    pending: Option<(PathBuf, win::Stamp, BTreeMap<String, String>)>,
    ticket: u64,
}

impl Documents {
    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op {
            "doc.load" => Ok(json!(files::text_file(
                &files::paths(request, 1, false)?[0],
                LIMIT
            )?)),
            "doc.lookup" => lookup(request),
            "doc.review" => {
                self.pending = None;
                let text = source(request)?;
                let query = request["query"].as_str().unwrap_or_default().trim();
                match field(request, "tool")? {
                    "templates" => render(&text, request),
                    "hosts" => Ok(hosts(&text).filtered(query)),
                    "registry" => Ok(registry(&text).filtered(query)),
                    "profiles" => {
                        let values = variables(&text)?;
                        let normalized = values
                            .iter()
                            .map(|(k, v)| format!("{k}={v}"))
                            .collect::<Vec<_>>()
                            .join("\n");
                        if let Some(exe) = request["program"].as_str().filter(|s| !s.is_empty()) {
                            let path = PathBuf::from(exe);
                            ensure!(
                                path.extension()
                                    .is_some_and(|s| s.eq_ignore_ascii_case("exe")),
                                "Choose a local EXE without arguments."
                            );
                            let stamp = win::stamp(&files::check(&path, false)?)?;
                            self.ticket += 1;
                            self.pending = Some((path, stamp, values));
                        }
                        Ok(
                            json!({"text":normalized,"info":"Applies only to one child process · no arguments",
                            "ticket":self.pending.as_ref().map(|_|self.ticket)}),
                        )
                    }
                    _ => bail!("Choose a document tool."),
                }
            }
            "doc.cancel" => {
                self.pending = None;
                Ok(json!(true))
            }
            "doc.launch" => {
                let (exe, stamp, values) =
                    self.pending.take().context("Review the profile first.")?;
                confirmed(request)?;
                ensure!(request["ticket"] == self.ticket, "The review changed.");
                let _parents = local::parents(&exe)?;
                let file = win::open(&exe, false)?;
                ensure!(
                    stamp == win::stamp(&file)?,
                    "The executable changed. Review the profile again."
                );
                Command::new(&exe)
                    .current_dir(exe.parent().context("Missing program folder.")?)
                    .envs(values)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?;
                Ok(json!(true))
            }
            _ => bail!("Unknown document command."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_conflicts_are_split_by_address_family_and_registry_deletes_visible() {
        let r = hosts("127.0.0.1 EXAMPLE\n::1 example\n127.0.0.2 example");
        assert_eq!(r.warnings.len(), 1);
        assert!(r.warnings[0].contains("conflicting"));
        let r = registry(
            "[HKEY_CURRENT_USER\\Example]\n@=dword:0000000f\n\"x\"=-\n\"v\"=hex:01,\\\n 02\n[-HKEY_CURRENT_USER\\Old]",
        );
        assert_eq!(r.warnings.len(), 2);
        assert!(r.rows[1].1.contains("15"));
        assert!(r.rows[3].1.contains("01, 02"));
    }
    #[test]
    fn template_is_one_pass_and_environment_requires_a_separate_review() -> Result<()> {
        let out = render(
            "{{title}} {{ author }} {{unknown}}",
            &json!({"title":"{{date}}","author":"Test"}),
        )?;
        assert_eq!(out["text"], "{{date}} Test {{unknown}}");
        assert!(variables("x=1\nX=2").is_err());
        assert_eq!(variables("TEST=a=b")?["TEST"], "a=b");
        let mut doc = Documents::default();
        assert!(doc.handle("doc.lookup", &json!({})).is_err());
        assert!(
            doc.handle("doc.launch", &json!({"confirmed":true}))
                .is_err()
        );
        Ok(())
    }
}
