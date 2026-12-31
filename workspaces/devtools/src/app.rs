mod editor;
mod handoff;
mod library;
mod preview;

use crate::{
    tools::{self, CANCELLED, EDIT_LIMIT, FIELD_LIMIT, Input, NAV, Output, Preview, Request, Tool},
    work::{Completed, Task, Worker},
};
use pulse_ui::{
    Palette, Shell, eframe,
    egui::{self, *},
};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

struct Desk {
    request: Request,
    output: Option<Arc<Output>>,
    error: Option<String>,
    stale: bool,
    changed: bool,
    second: bool,
    preview: bool,
    copyable: bool,
    page: usize,
    elapsed_ms: u128,
    focus: bool,
    generation: u64,
}

impl Desk {
    fn new(tool: &Tool, sample: bool) -> Self {
        Self {
            request: tool.request(sample),
            output: None,
            error: None,
            stale: false,
            changed: sample,
            second: false,
            preview: false,
            copyable: false,
            page: 0,
            elapsed_ms: 0,
            focus: !sample,
            generation: 0,
        }
    }

    fn edited(&mut self) {
        self.stale = self.output.is_some();
        self.changed = true;
        self.error = None;
    }

    fn active(&self) -> bool {
        self.changed || self.output.is_some()
    }

    fn show(&mut self, output: Arc<Output>, elapsed_ms: u128) {
        self.copyable =
            output.binary.is_none() && !output.text.is_empty() && !output.text.contains('\0');
        self.preview = matches!(
            output.preview,
            Some(Preview::Qr { .. } | Preview::Placeholder { .. })
        );
        self.output = Some(output);
        self.generation += 1;
        self.elapsed_ms = elapsed_ms;
        self.page = 0;
        self.error = None;
        self.stale = false;
    }

    fn target(&mut self, second: bool) -> &mut String {
        if second {
            &mut self.request.second
        } else {
            &mut self.request.text
        }
    }

    fn replace(&mut self, text: String, second: bool) {
        *self.target(second) = text;
        self.second = second;
        self.focus = true;
        self.edited();
    }
}

enum Action {
    Back,
    Search,
    Favorite(&'static Tool),
    Activate(&'static Tool),
    Run,
    Sample,
    Clear,
    ClearAll,
    Use,
    Send,
    Copy,
    Save(bool),
    Open,
    Dropped(PathBuf),
    Exit,
}

enum Prompt {
    Sample,
    Use,
    Clear,
    ClearAll,
    Open(PathBuf, bool),
    Choose {
        query: String,
        focus: bool,
        file: Option<PathBuf>,
    },
    SendTo(&'static Tool),
    Exit,
}

impl Prompt {
    fn wording(&self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Sample => (
                "Load the sample?",
                "This replaces this tool’s inputs, options and result with its example.",
                "Load and run",
            ),
            Self::Use => (
                "Use result as input?",
                "This replaces the selected input with the current text result.",
                "Replace",
            ),
            Self::Clear => (
                "Clear this workspace?",
                "Remove this tool’s input, file, options and result. Other tools and the Windows clipboard are unchanged.",
                "Clear",
            ),
            Self::ClearAll => (
                "Clear all workspaces?",
                "Remove all in-memory inputs, options and results. Favorites, exported files and the Windows clipboard are unchanged.",
                "Clear all",
            ),
            Self::Open(_, _) => (
                "Replace the current input?",
                "The new file replaces this input only after it has loaded successfully.",
                "Open",
            ),
            Self::Choose { .. } => ("Send to another tool", "No clipboard access.", "Send"),
            Self::SendTo(tool) => (
                tool.name,
                "The destination already has an input. Replace its primary input or file? Its other options and your source result will be kept.",
                "Replace and open",
            ),
            Self::Exit => (
                "Leave DevTools?",
                "Inputs and results are kept in memory only. Closing discards them and cancels pending work. Saved files and favorites remain.",
                "Close",
            ),
        }
    }
}

pub struct DevTools {
    shell: Shell,
    page: usize,
    current: Option<&'static Tool>,
    query: String,
    focus_search: bool,
    show_active: bool,
    reset_scroll: bool,
    favorites: BTreeSet<String>,
    desks: HashMap<&'static str, Desk>,
    worker: Worker,
    prompt: Option<Prompt>,
    closing: bool,
}

impl DevTools {
    pub fn new(cc: &eframe::CreationContext<'_>, mut shell: Shell) -> Self {
        let path = shell.dir.join("favorites.json");
        let mut favorites = BTreeSet::new();
        if path.exists() {
            let saved = fs::metadata(&path)
                .ok()
                .filter(|meta| meta.len() <= 16 * 1024)
                .and_then(|_| fs::read(path).ok())
                .and_then(|data| serde_json::from_slice::<BTreeSet<String>>(&data).ok());
            if let Some(items) = saved {
                favorites = items;
                favorites.retain(|id| tools::catalog().any(|(_, tool)| tool.id == id));
            } else {
                shell.notice("Favorites could not be loaded. Re-star tools to save a new list.");
            }
        }
        Self {
            shell,
            page: 0,
            current: None,
            query: String::new(),
            focus_search: true,
            show_active: false,
            reset_scroll: false,
            favorites,
            desks: HashMap::new(),
            worker: Worker::new(&cc.egui_ctx),
            prompt: std::env::args_os().nth(3).map(|path| Prompt::Choose {
                query: String::new(),
                focus: true,
                file: Some(path.into()),
            }),
            closing: false,
        }
    }

    fn toggle(&mut self, tool: &'static Tool) {
        if !self.favorites.remove(tool.id) {
            self.favorites.insert(tool.id.into());
        }
        let data = serde_json::to_vec(&self.favorites).expect("string IDs are serializable");
        if let Err(e) = pulse_ui::save(&self.shell.dir.join("favorites.json"), data) {
            self.shell
                .notice(format!("Favorites updated for this session only: {e}"));
        }
    }

    fn active_count(&self) -> usize {
        self.desks.values().filter(|d| d.active()).count()
    }

    fn browse(&mut self, page: usize) {
        self.current = None;
        self.page = page;
        self.query.clear();
        self.show_active = false;
        self.reset_scroll = true;
    }

    fn begin(&mut self, tool: &'static Tool, task: Task) {
        if let Err(e) = self.worker.start(tool, task) {
            self.shell.notice(e);
        }
    }

    fn run(&mut self, tool: &'static Tool) {
        let desk = self.desks.get_mut(tool.id).unwrap();
        desk.error = None;
        let request = desk.request.clone();
        self.begin(tool, Task::Run(request));
    }

    fn receive(&mut self, ctx: &Context) {
        let Some((job, outcome)) = self.worker.take() else {
            return;
        };
        let tool = job.tool;
        let Some(desk) = self.desks.get_mut(tool.id) else {
            return;
        };
        match outcome {
            Ok(Completed::Result(out)) => {
                editor::reset_output(ctx, tool);
                desk.show(out, job.started.elapsed().as_millis());
                if self.current.is_none_or(|t| t.id != tool.id) {
                    self.shell.notice(format!("{} · result ready", tool.name));
                }
            }
            Ok(Completed::Text { text, second, bom }) => {
                editor::reset_input(ctx, tool, second);
                desk.replace(text, second);
                if bom {
                    self.shell
                        .notice("Loaded text without its UTF-8 byte order mark.");
                }
            }
            Ok(Completed::Bytes(file)) => {
                desk.request.file = Some(file);
                desk.edited();
            }
            Ok(Completed::Saved) => {
                desk.error = None;
                self.shell.notice("Saved a new file.");
            }
            Err(e) if e == CANCELLED => {
                self.shell.notice("Cancelled. Your workspace is unchanged.")
            }
            Err(error) => {
                let end = error.floor_char_boundary(1600.min(error.len()));
                desk.error = Some(error[..end].to_owned());
                if self.current.is_none_or(|t| t.id != tool.id) {
                    self.shell.notice(format!(
                        "{} needs attention. Reopen it for details.",
                        tool.name
                    ));
                }
            }
        }
    }

    fn handle(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::Exit => {
                if self.active_count() > 0 || self.worker.job.is_some() {
                    self.prompt = Some(Prompt::Exit);
                } else {
                    self.closing = true;
                }
            }
            Action::Favorite(tool) => self.toggle(tool),
            Action::Back => {
                self.current = None;
                if self.show_active && self.active_count() == 0 {
                    self.show_active = false;
                }
            }
            Action::Search => {
                self.browse(0);
                self.focus_search = true;
            }
            Action::Activate(tool) => {
                self.current = Some(tool);
                let desk = self
                    .desks
                    .entry(tool.id)
                    .or_insert_with(|| Desk::new(tool, false));
                desk.focus = true;
                if tool.input == Input::Optional && !desk.active() && self.worker.job.is_none() {
                    self.run(tool);
                }
            }
            _ if self.worker.job.is_some() => self
                .shell
                .notice("Wait for the operation to finish or choose Cancel."),
            Action::Dropped(path) if self.current.is_none() => {
                self.prompt = Some(Prompt::Choose {
                    query: String::new(),
                    focus: true,
                    file: Some(path),
                });
            }
            Action::ClearAll => self.prompt = Some(Prompt::ClearAll),
            _ => {
                let Some(tool) = self.current else {
                    self.shell.notice("Choose a tool before dropping a file.");
                    return;
                };
                let desk = self.desks.get_mut(tool.id).unwrap();
                match action {
                    Action::Run => self.run(tool),
                    Action::Clear => self.prompt = Some(Prompt::Clear),
                    Action::Use => self.prompt = Some(Prompt::Use),
                    Action::Send => {
                        self.prompt = Some(Prompt::Choose {
                            query: String::new(),
                            focus: true,
                            file: None,
                        })
                    }
                    Action::Sample => {
                        if desk.changed {
                            self.prompt = Some(Prompt::Sample);
                        } else {
                            self.confirm(ctx, Prompt::Sample);
                        }
                    }
                    Action::Open | Action::Dropped(_) => {
                        if tool.input == Input::None {
                            self.shell.notice("This generator does not use files.");
                            return;
                        }
                        let path = match action {
                            Action::Dropped(path) => path,
                            _ => {
                                let title = if tool.input == Input::TextOrFile {
                                    "Open file · up to 16 MiB"
                                } else {
                                    "Open UTF-8 text · up to 128 KiB"
                                };
                                let Some(path) =
                                    rfd::FileDialog::new().set_title(title).pick_file()
                                else {
                                    return;
                                };
                                path
                            }
                        };
                        let second = desk.second;
                        let replace = if tool.input == Input::TextOrFile {
                            desk.request.file.is_some()
                        } else {
                            !desk.target(second).is_empty()
                        };
                        if replace {
                            self.prompt = Some(Prompt::Open(path, second));
                        } else {
                            self.begin(tool, Task::Open { path, second });
                        }
                    }
                    Action::Copy => {
                        let Some(out) = &desk.output else {
                            self.shell.notice("Run the tool first.");
                            return;
                        };
                        if out.binary.is_some() || out.text.contains('\0') {
                            self.shell
                                .notice("Save this result to preserve binary or null bytes.");
                        } else if out.text.is_empty() {
                            self.shell.notice("Nothing to copy. Clipboard unchanged.");
                        } else {
                            ctx.copy_text(out.text.clone());
                            self.shell
                                .notice("Copied the full text result to the Windows clipboard.");
                        }
                    }
                    Action::Save(png) => {
                        let Some(output) = desk.output.clone() else {
                            self.shell.notice("Run the tool first.");
                            return;
                        };
                        let ext = if png { "png" } else { output.extension };
                        let path = rfd::FileDialog::new()
                            .set_title("Save as a new file · existing files are never replaced")
                            .add_filter(ext.to_ascii_uppercase(), &[ext])
                            .set_file_name(format!("{}-result.{ext}", tool.id))
                            .save_file();
                        if let Some(path) = path {
                            self.begin(tool, Task::Save { path, output, png });
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        ctx.request_repaint();
    }

    fn confirm(&mut self, ctx: &Context, prompt: Prompt) {
        match prompt {
            Prompt::ClearAll => {
                for (_, tool) in tools::catalog() {
                    editor::reset(ctx, tool);
                }
                self.desks.clear();
                self.show_active = false;
                self.shell.notice("All workspaces cleared.");
            }
            Prompt::Exit => {
                if let Some(job) = &self.worker.job {
                    job.cancel();
                }
                self.closing = true;
            }
            Prompt::SendTo(tool) => self.send_to(ctx, tool),
            _ => {
                let Some(tool) = self.current else {
                    return;
                };
                let desk = self.desks.get_mut(tool.id).unwrap();
                match prompt {
                    Prompt::Clear | Prompt::Sample => {
                        let sample = matches!(prompt, Prompt::Sample);
                        editor::reset(ctx, tool);
                        *desk = Desk::new(tool, sample);
                        if sample {
                            self.run(tool);
                        }
                    }
                    Prompt::Open(path, second) => self.begin(tool, Task::Open { path, second }),
                    Prompt::Use => {
                        if let Some(output) = &desk.output {
                            let text = output.text.clone();
                            editor::reset_input(ctx, tool, desk.second);
                            desk.replace(text, desk.second);
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        ctx.request_repaint();
    }

    fn modal(&mut self, ctx: &Context) {
        let Some(mut prompt) = self.prompt.take() else {
            return;
        };
        if let Prompt::Choose { query, focus, file } = &mut prompt {
            if !self.destination_picker(ctx, query, focus, file.as_deref()) {
                self.prompt = Some(prompt);
            }
            return;
        }
        let (title, text, action) = prompt.wording();
        let t = self.shell.t;
        let mut accept = false;
        let dismiss = pulse_ui::dialog(ctx, t, title, |ui| {
            ui.label(text);
            ui.add_space(4.);
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancel").clicked();
                accept = pulse_ui::primary(ui, t, action).clicked();
                accept || cancel
            })
            .inner
        });
        if !dismiss {
            self.prompt = Some(prompt);
        } else if accept {
            self.confirm(ctx, prompt);
        }
    }

    fn shortcuts(&self, ctx: &Context) -> Option<Action> {
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::CTRL, Key::K)
                || (self.current.is_some() && i.consume_key(Modifiers::CTRL, Key::F))
            {
                return Some(Action::Search);
            }
            let tool = self.current?;
            if i.consume_key(Modifiers::CTRL, Key::D) {
                Some(Action::Favorite(tool))
            } else if i.consume_key(Modifiers::CTRL, Key::Enter) {
                Some(Action::Run)
            } else if i.consume_key(Modifiers::CTRL, Key::O) {
                Some(Action::Open)
            } else if i.consume_key(Modifiers::CTRL, Key::S) {
                Some(Action::Save(false))
            } else if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::C) {
                Some(Action::Copy)
            } else if i.consume_key(Modifiers::NONE, Key::Escape) {
                Some(Action::Back)
            } else {
                None
            }
        })
    }

    fn busy(&self, ui: &mut Ui) {
        if let Some(job) = &self.worker.job {
            ui.ctx().request_repaint_after(Duration::from_millis(80));
            ui.horizontal(|ui| {
                ui.spinner();
                let verb = if job.cancelling() {
                    "Cancelling"
                } else {
                    job.label
                };
                ui.label(format!(
                    "{verb} · {} · {:.1} s",
                    job.tool.name,
                    job.started.elapsed().as_secs_f32()
                ));
                if ui
                    .add_enabled(!job.cancelling(), Button::new("Cancel"))
                    .clicked()
                {
                    job.cancel();
                }
            });
        }
    }
}

impl eframe::App for DevTools {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.receive(ctx);
        if ctx.input(|i| i.viewport().close_requested())
            && (!self.closing || self.worker.job.is_some())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if !self.closing {
                self.handle(ctx, Action::Exit);
            }
        }
        if self.closing && self.worker.job.is_none() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let blocked = self.prompt.is_some() || self.closing;
        let mut action = if blocked { None } else { self.shortcuts(ctx) };
        let dropped = pulse_ui::dropped(ctx);
        if !blocked && !dropped.is_empty() {
            if dropped.len() == 1 {
                action = Some(Action::Dropped(dropped[0].clone()));
            } else {
                self.shell.notice("Drop one file at a time.");
            }
        }
        let mut rejected = false;
        ctx.input_mut(|i| {
            i.events.retain(|event| {
                if let Event::Paste(text) = event
                    && (text.len() > EDIT_LIMIT || text.contains('\0'))
                {
                    rejected = true;
                    return false;
                }
                true
            })
        });
        if rejected {
            self.shell
                .notice("Paste not applied. Use up to 128 KiB of text without null bytes.");
        }
        let mut nav = if self.current.is_some() {
            usize::MAX
        } else {
            self.page
        };
        let hint = if ctx.content_rect().height() >= 600. {
            "Ctrl+K   Find a tool"
        } else {
            ""
        };
        self.shell.nav(ctx, &mut nav, NAV, hint);
        if !blocked && nav < NAV.len() && (self.current.is_some() || nav != self.page) {
            self.browse(nav);
            action = None;
        }
        let t = self.shell.t;
        pulse_ui::body(t).show(ctx, |ui| {
            if self.closing {
                ui.disable();
            }
            ui.spacing_mut().item_spacing.y = 8.;
            self.busy(ui);
            let clicked = if let Some(tool) = self.current {
                let favorite = self.favorites.contains(tool.id);
                let desk = self.desks.get_mut(tool.id).unwrap();
                let busy = self.worker.job.is_some();
                editor::show(ui, t, tool, desk, favorite, busy)
            } else {
                self.library(ui, t)
            };
            if !blocked && clicked.is_some() {
                action = clicked;
            }
        });
        if let Some(action) = action {
            self.handle(ctx, action);
        }
        self.modal(ctx);
        self.shell.finish(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_mark_previous_results_and_keep_both_inputs_separate() {
        let (_, tool) = tools::catalog()
            .find(|(_, tool)| tool.id == "diff")
            .unwrap();
        let mut desk = Desk::new(tool, true);
        desk.show(Arc::new(tool.run(&desk.request).unwrap()), 0);
        desk.replace("new".into(), true);
        assert_eq!(desk.request.text, tool.sample);
        assert_eq!(desk.request.second, "new");
        assert!(desk.stale && desk.output.is_some());
        desk.show(Arc::new(tool.run(&desk.request).unwrap()), 0);
        assert!(!desk.stale);
        assert!(desk.output.as_ref().unwrap().text.contains("+new"));
    }
}
