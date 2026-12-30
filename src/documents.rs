use crate::catalog::Tool;
use anyhow::{Context, Result, bail, ensure};
use pulse_ui::{self as p, Shell, egui::*};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    net::IpAddr,
    path::{Path, PathBuf},
    process::Command,
};

const LIMIT: usize = 512 * 1024;

fn load(file: &Path) -> Result<String> {
    let mut bytes = Vec::new();
    fs::File::open(file)?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= LIMIT, "Select a file smaller than 512 KiB.");
    let text = if let Some(data) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let (words, tail) = data.as_chunks::<2>();
        ensure!(tail.is_empty(), "Truncated UTF-16 file.");
        String::from_utf16(
            &words
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        )?
    } else {
        String::from_utf8(
            bytes
                .strip_prefix(&[0xef, 0xbb, 0xbf])
                .unwrap_or(&bytes)
                .to_vec(),
        )
        .context("Use UTF-8 or UTF-16 LE with a BOM.")?
    };
    ensure!(!text.contains('\0'), "Binary content isn't supported.");
    Ok(text)
}

pub fn write_new(path: &Path, data: impl AsRef<[u8]>) -> Result<()> {
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().context("Choose a destination folder")?)?;
    tmp.write_all(data.as_ref())?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)
        .context("Choose a new name in a writable folder; existing files aren't replaced.")?;
    Ok(())
}

#[derive(Default)]
struct Report {
    rows: Vec<(String, String)>,
    warnings: Vec<String>,
}

fn hosts(source: &str) -> Report {
    let mut result = Report::default();
    let mut seen = BTreeMap::new();
    for (line, data) in source.lines().enumerate() {
        let mut tokens = data.split('#').next().unwrap().split_whitespace();
        let Some(addr) = tokens.next() else { continue };
        let Ok(ip) = addr.parse::<IpAddr>() else {
            result
                .warnings
                .push(format!("Line {}: invalid address {addr}", line + 1));
            continue;
        };
        if tokens.clone().next().is_none() {
            result
                .warnings
                .push(format!("Line {}: no host name", line + 1));
        }
        for name in tokens {
            let name = name.to_ascii_lowercase();
            if name.len() > 253
                || name.split('.').any(|s| {
                    s.is_empty()
                        || s.len() > 63
                        || s.starts_with('-')
                        || s.ends_with('-')
                        || s.bytes().any(|c| !c.is_ascii_alphanumeric() && c != b'-')
                })
            {
                result
                    .warnings
                    .push(format!("Line {}: check host name {name}", line + 1));
            }
            if let Some(last) = seen.insert((name.clone(), ip.is_ipv6()), ip) {
                let issue = if last == ip {
                    "duplicate"
                } else {
                    "conflicting address"
                };
                result.warnings.push(format!(
                    "Line {}: {issue} for {name} (earlier: {last})",
                    line + 1
                ));
            }
            result.rows.push((name, ip.to_string()));
        }
    }
    result
}

fn registry(source: &str) -> Report {
    let mut report = Report::default();
    let mut key = None;
    let mut continued = false;
    let mut path_bytes = 0;
    for (num, line) in source.lines().enumerate() {
        let s = line.trim();
        if s.is_empty() || s.starts_with(';') {
            continue;
        }
        if continued {
            if let Some((_, v)) = report.rows.last_mut() {
                v.push(' ');
                v.push_str(s.trim_end_matches('\\'));
            }
            continued = s.ends_with('\\');
            continue;
        }
        if s == "Windows Registry Editor Version 5.00" || s == "REGEDIT4" {
            continue;
        }
        if let Some(k) = s.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let del = k.starts_with('-');
            let path = k.trim_start_matches('-');
            if !path.starts_with("HKEY_") {
                report
                    .warnings
                    .push(format!("Line {}: check the key name", num + 1));
            }
            if del {
                report.warnings.push(format!("Deletes key {path}"));
            }
            report.rows.push((
                path.to_string(),
                if del { "DELETE KEY" } else { "Key" }.into(),
            ));
            key = (!del).then_some(path);
            continue;
        }
        let pair = if let Some(v) = s.strip_prefix("@=") {
            Some(("(Default)", v))
        } else {
            s.strip_prefix('"').and_then(|v| v.split_once("\"="))
        };
        if let (Some(k), Some((name, value))) = (key, pair) {
            path_bytes += k.len();
            if path_bytes > 4 * 1024 * 1024 {
                report.warnings.push(format!(
                    "Review truncated at line {}. Split the file to inspect the remaining values.",
                    num + 1
                ));
                break;
            }
            let value = value.trim();
            let parsed = if value == "-" {
                report.warnings.push(format!("Deletes value {name} in {k}"));
                "DELETE VALUE".to_owned()
            } else if let Some(v) = value.strip_prefix("dword:") {
                u32::from_str_radix(v, 16)
                    .map(|i| format!("DWORD  {i}  (0x{v})"))
                    .unwrap_or_else(|_| {
                        report
                            .warnings
                            .push(format!("Line {}: invalid DWORD", num + 1));
                        format!("Invalid DWORD: {v}")
                    })
            } else {
                value.trim_end_matches('\\').to_string()
            };
            continued = value.ends_with('\\');
            report.rows.push((format!("{k}  /  {name}"), parsed));
        } else {
            report.warnings.push(format!(
                "Line {}: unrecognized entry or missing key",
                num + 1
            ));
        }
    }
    if continued {
        report.warnings.push("Incomplete final value".into());
    }
    report
}

fn variables(source: &str) -> Result<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    for (i, line) in source.lines().enumerate() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .with_context(|| format!("Use NAME=value on line {}", i + 1))?;
        let key = key.trim().to_ascii_uppercase();
        ensure!(
            !key.is_empty()
                && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                && !key.as_bytes()[0].is_ascii_digit()
                && !value.contains('\0'),
            "Invalid name or value on line {}",
            i + 1
        );
        ensure!(
            values.insert(key.clone(), value.to_owned()).is_none(),
            "Duplicate variable: {key}"
        );
    }
    ensure!(!values.is_empty(), "Add at least one NAME=value line.");
    Ok(values)
}

fn render(input: &str, title: &str, author: &str, now: chrono::DateTime<chrono::Local>) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some((part, tail)) = rest.split_once("{{") {
        out.push_str(part);
        let Some((key, next)) = tail.split_once("}}") else {
            out.push_str("{{");
            rest = tail;
            break;
        };
        match key.trim() {
            "title" => out.push_str(title),
            "author" => out.push_str(author),
            "date" => out.push_str(&now.format("%Y-%m-%d").to_string()),
            "time" => out.push_str(&now.format("%H:%M").to_string()),
            _ => {
                out.push_str("{{");
                out.push_str(key);
                out.push_str("}}");
            }
        }
        rest = next;
    }
    out.push_str(rest);
    out
}

pub fn command_paths(path: &std::ffi::OsStr, name: &str) -> Result<Vec<(PathBuf, String)>> {
    let name = name.trim();
    ensure!(
        name.len() <= 160
            && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|', '\0'])
            && name != "."
            && name != "..",
        "Type a command name, not a path."
    );
    let mut seen = BTreeSet::new();
    let mut result = vec![];
    for dir in std::env::split_paths(path).take(256) {
        let display = dir.to_string_lossy().to_lowercase();
        let status = if !seen.insert(display.clone()) {
            "Duplicate".into()
        } else if !dir.is_absolute() || display.starts_with("\\\\") {
            "Relative or network path skipped".into()
        } else if !dir.is_dir() {
            "Not accessible".into()
        } else if name.is_empty() {
            "OK".into()
        } else {
            let found = ["", ".exe", ".com", ".bat", ".cmd", ".ps1"]
                .into_iter()
                .map(|s| format!("{name}{s}"))
                .filter(|f| dir.join(f).is_file())
                .collect::<Vec<_>>()
                .join(", ");
            if found.is_empty() { "-".into() } else { found }
        };
        result.push((dir, status));
    }
    Ok(result)
}

#[derive(Default)]
pub struct Document {
    input: String,
    filter: String,
    title: String,
    author: String,
    program: Option<PathBuf>,
    confirm: bool,
    report: Report,
    changed: bool,
    unsaved: bool,
    pending: Option<std::sync::Arc<p::Latest<Result<Report>>>>,
    load: Option<(String, String)>,
}

impl Document {
    fn replace(&mut self, data: String) {
        self.input = data;
        self.filter.clear();
        self.changed = true;
        self.unsaved = false;
        self.confirm = false;
    }

    pub fn unsaved(&self) -> bool {
        self.unsaved
    }

    fn load_or_confirm(&mut self, data: String, name: String) {
        if self.input.is_empty() {
            self.replace(data);
        } else {
            self.load = Some((data, name));
        }
    }

    pub fn open(&mut self, path: &Path) -> Result<()> {
        self.load_or_confirm(load(path)?, path.display().to_string());
        Ok(())
    }

    pub fn show(&mut self, tool: Tool, ui: &mut Ui, shell: &mut Shell) {
        let t = shell.t;
        if let Err(e) = self.editor(tool, ui, shell) {
            shell.notice(format!("{e:#}"));
        }
        if let Some((_, name)) = &self.load {
            let mut accept = false;
            if p::dialog(ui.ctx(), t, "Replace the current text?", |ui| {
                ui.label(name);
                accept = ui.button("Replace").clicked();
                ui.button("Cancel").clicked() || accept
            }) && let Some((data, _)) = self.load.take()
                && accept
            {
                self.replace(data);
            }
        }
    }

    fn editor(&mut self, tool: Tool, ui: &mut Ui, shell: &mut Shell) -> Result<()> {
        let t = shell.t;
        if tool == Tool::Path {
            return self.paths(ui, shell);
        }
        let (help, filename) = match tool {
            Tool::Profiles => (
                "NAME=value, one per line. Applies only to an executable you choose. Profiles are plain text; don't save secrets.",
                "profile.env",
            ),
            Tool::Registry => (
                "Open a .reg file to inspect keys, values and deletions. Nothing is applied to Windows.",
                "registry-review.txt",
            ),
            Tool::Hosts => (
                "Enter IP addresses and aliases. Save a new working copy only. No changes to the system hosts file.",
                "hosts-review.txt",
            ),
            _ => (
                "Insert {{title}}, {{author}}, {{date}} and {{time}}. Save the source for reuse or create a new document.",
                "template.txt",
            ),
        };
        ui.label(p::small(t, help));
        let mut open = false;
        let mut save = false;
        let mut builtin = None;
        ui.horizontal_wrapped(|ui|{
            open=ui.button("Open file").clicked();
            save=ui.add_enabled(!self.input.is_empty(),Button::new("Save source as")).clicked();
            if tool==Tool::Templates {
                for (label,value) in [("Meeting","# {{title}}\n{{date}} - {{author}}\n\n## Agenda\n\n## Decisions\n\n## Actions\n- [ ] "),("Daily note","# {{date}} / {{title}}\n\n- Priority:\n- Progress:\n- Next:\n"),("Issue","# {{title}}\nReported by {{author}} on {{date}}\n\n## Reproduce\n1. \n\nExpected:\nActual:\n")] {
                    if ui.button(label).clicked(){builtin=Some((value,label));}
                }
            }
        });
        if let Some((value, label)) = builtin {
            self.load_or_confirm(value.into(), label.into());
        }
        let file = p::dropped(ui.ctx())
            .into_iter()
            .next()
            .or_else(|| open.then(|| rfd::FileDialog::new().pick_file()).flatten());
        if let Some(file) = file {
            self.open(&file)?;
        }
        if save && let Some(path) = rfd::FileDialog::new().set_file_name(filename).save_file() {
            write_new(&path, self.input.as_bytes())?;
            self.unsaved = false;
            shell.notice("New copy saved.");
        }
        if tool == Tool::Templates {
            ui.horizontal_wrapped(|ui| {
                ui.label("Title");
                ui.add(
                    TextEdit::singleline(&mut self.title)
                        .desired_width(220.)
                        .char_limit(120),
                );
                ui.label("Author");
                ui.add(
                    TextEdit::singleline(&mut self.author)
                        .desired_width(185.)
                        .char_limit(80),
                );
            });
        }
        let mut create = None;
        let mut choose = false;
        let mut run = false;
        p::card_row(ui, t, 2, |cols| {
            let height = (cols[0].ctx().content_rect().height() - 314.).clamp(180., 650.);
            cols[0].scope(|ui| {
                ui.label(p::section("Source"));
                ScrollArea::vertical()
                    .id_salt("source")
                    .max_height(height)
                    .show(ui, |ui| {
                        if ui
                            .add(
                                TextEdit::multiline(&mut self.input)
                                    .code_editor()
                                    .char_limit(LIMIT)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(12),
                            )
                            .changed()
                        {
                            self.changed = true;
                            self.unsaved = true;
                            self.confirm = false;
                        }
                    });
            });
            cols[1].scope(|ui| {
                if tool == Tool::Templates {
                    let output =
                        render(&self.input, &self.title, &self.author, chrono::Local::now());
                    ui.horizontal_wrapped(|ui| {
                        if p::primary(ui, t, "Create file").clicked() {
                            create = Some(output.clone());
                        }
                        if ui.button("Copy result").clicked() {
                            ui.ctx().copy_text(output.clone());
                        }
                    });
                    ScrollArea::vertical().max_height(height).show(ui, |ui| {
                        ui.monospace(output);
                    });
                } else if tool == Tool::Profiles {
                    ui.label(p::section("Launch with overrides"));
                    match variables(&self.input) {
                        Err(e) => {
                            ui.colored_label(t.warning, e.to_string());
                        }
                        Ok(map) => {
                            ui.label(format!(
                                "{} overrides: {}",
                                map.len(),
                                map.keys().cloned().collect::<Vec<_>>().join(", ")
                            ));
                            choose = ui.button("Choose trusted executable").clicked();
                            if let Some(program) = &self.program {
                                ui.label(program.display().to_string());
                                ui.checkbox(
                                    &mut self.confirm,
                                    "I reviewed the profile and trust this program",
                                );
                                run = ui
                                    .add_enabled(self.confirm, Button::new("Launch once"))
                                    .clicked();
                            }
                        }
                    }
                } else {
                    if self.changed {
                        self.report = if tool == Tool::Hosts {
                            hosts(&self.input)
                        } else {
                            registry(&self.input)
                        };
                        self.changed = false;
                    }
                    self.results(ui, t, height);
                }
            });
        });
        if choose
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Application", &["exe"])
                .pick_file()
        {
            ensure!(
                path.extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
                    && path.is_absolute(),
                "Select an EXE."
            );
            self.program = Some(path);
            self.confirm = false;
        }
        if run && let Some(file) = &self.program {
            self.confirm = false;
            let child = Command::new(file).envs(variables(&self.input)?).spawn()?;
            shell.notice(format!(
                "Started process {}. Windows settings were not changed.",
                child.id()
            ));
        }
        if let Some(data) = create {
            if data.is_empty() {
                bail!("Add some template text first.")
            }
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name("New document.md")
                .save_file()
            {
                write_new(&path, data)?;
                shell.notice("Created a new document.");
            }
        }
        Ok(())
    }

    fn results(&mut self, ui: &mut Ui, t: p::Palette, height: f32) {
        let r = &self.report;
        p::filter_bar(
            ui,
            t,
            &mut self.filter,
            "Filter results",
            &format!("{} entries", r.rows.len()),
        );
        let mut search = p::TextFilter::new(&self.filter);
        let items = r
            .rows
            .iter()
            .filter(|(k, v)| search.matches(k) || search.matches(v))
            .collect::<Vec<_>>();
        if !r.warnings.is_empty() {
            ui.colored_label(t.warning, format!("{} notes", r.warnings.len()));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Copy report").clicked() {
                let report = r
                    .warnings
                    .iter()
                    .cloned()
                    .chain(items.iter().map(|(k, v)| format!("{k}\t{v}")))
                    .collect::<Vec<_>>()
                    .join("\n");
                ui.ctx().copy_text(report);
            }
            if self.pending.is_some() {
                ui.spinner();
            }
        });
        ScrollArea::vertical()
            .id_salt("report")
            .max_height(height)
            .show_rows(ui, 42., items.len() + r.warnings.len(), |ui, range| {
                for i in range {
                    if let Some(msg) = r.warnings.get(i) {
                        ui.add_sized(
                            [ui.available_width(), 42.],
                            Label::new(RichText::new(msg).color(t.warning)).truncate(),
                        )
                        .on_hover_text(msg);
                    } else {
                        let (k, v) = items[i - r.warnings.len()];
                        let (rect, response) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::click());
                        let (a, b) = rect.split_top_bottom_at_y(rect.center().y);
                        p::text(ui, a, k, p::bold(14.), t.ink, Align::Min);
                        p::text(ui, b, v, FontId::monospace(13.), t.sub, Align::Min);
                        if response
                            .on_hover_text(format!("{k}\n{v}\nClick to copy"))
                            .clicked()
                        {
                            ui.ctx().copy_text(format!("{k}\t{v}"));
                        }
                    }
                }
            });
    }

    fn paths(&mut self, ui: &mut Ui, shell: &mut Shell) -> Result<()> {
        if let Some(result) = self.pending.as_ref().and_then(|s| s.take()) {
            self.pending = None;
            self.report = result?;
        }
        ui.label("Inspect this process's PATH in search order. Enter a command name or leave it blank to check directories. No programs are run.");
        let mut check = false;
        ui.horizontal(|ui| {
            let field = ui.add_enabled(
                self.pending.is_none(),
                TextEdit::singleline(&mut self.input)
                    .char_limit(160)
                    .hint_text("For example: cargo"),
            );
            if field.changed() {
                self.report = Report::default();
            }
            check = (field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                || ui
                    .add_enabled(self.pending.is_none(), Button::new("Check PATH"))
                    .clicked();
        });
        if check && self.pending.is_none() {
            let target = self.input.clone();
            let results = p::Latest::new(ui.ctx());
            self.pending = Some(results.clone());
            std::thread::spawn(move || {
                results.post(
                    command_paths(&std::env::var_os("PATH").unwrap_or_default(), &target).map(
                        |v| {
                            let mut r = Report::default();
                            let mut matches = 0;
                            for (dir, status) in v {
                                if !target.trim().is_empty()
                                    && status
                                        .to_lowercase()
                                        .starts_with(&target.trim().to_lowercase())
                                {
                                    matches += 1;
                                }
                                if status != "-" {
                                    r.rows.push((dir.display().to_string(), status));
                                }
                            }
                            if !target.trim().is_empty() && matches == 0 {
                                r.warnings
                                    .push("No matching command in checked folders.".into());
                            }
                            if matches > 1 {
                                r.warnings.push(format!(
                                    "{matches} folders contain a match. Check the order."
                                ));
                            }
                            r
                        },
                    ),
                );
            });
        }
        self.results(
            ui,
            shell.t,
            (ui.ctx().content_rect().height() - 280.).max(170.),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dual_stack_aliases_are_valid_but_conflicts_are_not() {
        let a = hosts("127.0.0.1 localhost demo\n::1 LOCALHOST # same machine\n127.0.0.2 Demo");
        assert_eq!(a.rows.len(), 4);
        assert_eq!(a.warnings.len(), 1);
    }
    #[test]
    fn registry_deletions_and_continuations_stay_visible() {
        let a = registry(
            "[HKEY_CURRENT_USER\\Demo]\n@=hex:ab,\\\n  cd\n\"Old\"=-\n[-HKEY_CURRENT_USER\\Empty]",
        );
        assert!(a.rows[1].1.contains("cd"));
        assert_eq!(a.warnings.len(), 2);
    }
    #[test]
    fn profile_validation_and_expansion_do_not_evaluate_inputs() {
        assert!(variables("MODE=a\nmode=b").is_err());
        assert_eq!(variables("QUERY=a=b").unwrap()["QUERY"], "a=b");
        assert_eq!(
            render(
                "{{title}} {{unknown}}",
                "{{date}}",
                "",
                chrono::Local::now()
            ),
            "{{date}} {{unknown}}"
        );
    }
    #[test]
    fn exports_do_not_overwrite_existing_documents() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.txt");
        write_new(&path, b"first").unwrap();
        assert!(write_new(&path, b"second").is_err());
        assert_eq!(load(&path).unwrap(), "first");
    }
}
