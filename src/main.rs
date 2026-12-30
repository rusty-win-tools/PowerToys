#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod board;
mod catalog;
mod color;
mod desktop;
mod documents;
mod integrity;
mod library;
mod native;
mod quick;
mod screen;
mod text;
mod zones;

use catalog::{TOOLS, Tool};
use library::{Action, Library};
use pulse_ui::{self as p, Shell, eframe, egui::*};
use std::collections::HashMap;

fn workspace(name: &str) -> Option<fn()> {
    TOOLS
        .iter()
        .find(|entry| format!("{:?}", entry.tool) == name)?
        .workspace
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|v| v == "--workspace") {
        if let Some(run) = args.next().and_then(|arg| workspace(arg.to_str()?)) {
            run();
        } else {
            p::native::message(
                "Rusty Power Toys",
                "Unknown workspace. Open the dashboard to choose a tool.",
            );
        }
        return;
    }
    pulse_ui::run("PowerToys", |cc, shell| Toolbox {
        board: board::Board::new(&cc.egui_ctx),
        zones: zones::Editor::new(&shell.dir),
        screen: screen::Screen::new(shell.t),
        text: text::Bench::default(),
        library: Library::new(cc, &shell),
        typing: quick::Typing::default(),
        map: quick::Map::default(),
        focus: quick::Focus::default(),
        check: integrity::Check::default(),
        documents: HashMap::new(),
        tool: None,
        page: if std::env::args_os().len() > 1 { 3 } else { 0 },
        close_problem: None,
        closing: false,
        discard: false,
        exit_anyway: false,
        shell,
    });
}

struct Toolbox {
    shell: Shell,
    board: board::Board,
    zones: zones::Editor,
    screen: screen::Screen,
    text: text::Bench,
    library: Library,
    typing: quick::Typing,
    map: quick::Map,
    focus: quick::Focus,
    check: integrity::Check,
    documents: HashMap<Tool, documents::Document>,
    tool: Option<Tool>,
    page: usize,
    close_problem: Option<String>,
    closing: bool,
    discard: bool,
    exit_anyway: bool,
}

const NAV: &[(&str, &str)] = &[
    ("\u{e80a}", "All utilities"),
    ("\u{e718}", "Pinned"),
    ("\u{e823}", "Recent"),
    ("\u{e8b7}", "File tray"),
    ("\u{e765}", "Shortcuts"),
    ("\u{e713}", "Preferences"),
];

impl Toolbox {
    fn act(&mut self, ctx: &Context, action: Action) {
        match self.library.act(ctx, action) {
            Err(e) => self.shell.notice(format!("{e:#}")),
            Ok(Some(tool)) => {
                if let Action::Files(_) = action {
                    let files = self.library.selection();
                    let result = match tool {
                        Tool::Integrity => self.check.open(ctx, files),
                        _ => self.documents.entry(tool).or_default().open(&files[0]),
                    };
                    if let Err(e) = result {
                        self.shell.notice(format!("{e:#}"));
                        return;
                    }
                }
                self.screen.cancel();
                self.tool = Some(tool);
                self.page = NAV.len();
                ctx.request_repaint();
            }
            Ok(None) => {}
        }
    }

    fn go(&mut self, page: usize) {
        self.page = page;
        self.tool = None;
        self.screen.cancel();
        self.library.reset();
    }
}

impl eframe::App for Toolbox {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.exit_anyway {
            self.screen.cancel();
            if !self.discard && self.documents.values().any(documents::Document::unsaved) {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.closing = true;
            } else if let Err(error) = self.board.release_for_exit() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.tool = Some(Tool::Board);
                self.page = NAV.len();
                self.close_problem = Some(error);
            }
        }
        let old = self.tool;
        if self.close_problem.is_none() && !self.closing {
            if let Some((tool, hwnd)) = self.library.poll(ctx) {
                if tool == Tool::Board {
                    let result = self.board.toggle_foreground(hwnd);
                    self.shell
                        .notice(result.map(str::to_string).unwrap_or_else(|e| e));
                }
                self.act(ctx, Action::Open(tool));
            }
            let dropped = p::dropped(ctx);
            if !dropped.is_empty()
                && !matches!(
                    self.tool,
                    Some(
                        Tool::Integrity
                            | Tool::Hosts
                            | Tool::Templates
                            | Tool::Registry
                            | Tool::Profiles
                    )
                )
            {
                self.library.add(dropped);
                self.go(3);
            }
            for (key, tool) in [
                (Key::Num1, Tool::Board),
                (Key::Num2, Tool::Mixer),
                (Key::Num3, Tool::Text),
                (Key::Num4, Tool::Ruler),
            ] {
                if ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, key)) {
                    self.act(ctx, Action::Open(tool));
                }
            }
            if ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, Key::K)) {
                self.go(0);
            }
        }
        let before = self.page;
        self.shell
            .nav(ctx, &mut self.page, NAV, "Ctrl+K   Find a tool");
        if self.page != before {
            self.go(self.page);
        }
        let t = self.shell.t;
        if let Some(timer) = self.focus.status(ctx, &mut self.shell) {
            TopBottomPanel::bottom("timer").show(ctx, |ui| {
                if ui.button(timer).clicked() {
                    self.act(ctx, Action::Open(Tool::Focus));
                }
            });
        }
        p::body(t).show(ctx, |ui| {
            let Some(tool) = self.tool else {
                if let Some(action) = self.library.home(ui, &mut self.shell, self.page) {
                    self.act(ctx, action);
                }
                return;
            };
            ui.horizontal(|ui| {
                if ui.button("All utilities   Ctrl+K").clicked() {
                    self.go(0);
                }
                ui.label(p::small(t, catalog::GROUPS[tool.entry().group]));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(self.library.favorite(tool)).clicked() {
                        self.act(ctx, Action::Favorite(tool));
                    }
                });
            });
            if self.tool.is_none() {
                return;
            }
            ScrollArea::vertical()
                .id_salt(("page", tool))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if !matches!(tool, Tool::Board | Tool::Mixer | Tool::Ruler | Tool::Text) {
                        ui.heading(tool.entry().name);
                    }
                    match tool {
                        Tool::Board => self.board.show(ui, &mut self.shell),
                        Tool::Zones => self.board.zones(ui, &mut self.shell, &mut self.zones),
                        Tool::Sets => self.library.sets(ui, &mut self.shell),
                        Tool::Text => self.text.show(ui, &mut self.shell, old != self.tool),
                        Tool::Mixer | Tool::Ruler => {
                            self.screen.show(ui, &mut self.shell, tool == Tool::Mixer)
                        }
                        Tool::Jump | Tool::Displays => {
                            self.map.show(ui, &mut self.shell, tool == Tool::Jump)
                        }
                        Tool::Guide => self.typing.guide(ui, &mut self.shell),
                        Tool::Accents => self.typing.accents(ui, &mut self.shell),
                        Tool::Focus => self.focus.show(ui, &mut self.shell),
                        Tool::Integrity => self.check.show(ui, &mut self.shell),
                        Tool::Registry
                        | Tool::Templates
                        | Tool::Hosts
                        | Tool::Profiles
                        | Tool::Path => {
                            self.documents
                                .entry(tool)
                                .or_default()
                                .show(tool, ui, &mut self.shell)
                        }
                        _ => unreachable!("Workspace windows are separate instances"),
                    }
                });
        });
        if self.closing {
            let mut discard = false;
            let mut review = None;
            let modal = Modal::new("unsaved".into()).show(ctx, |ui| {
                ui.heading("Unsaved sources");
                ui.label("Open a source to save your edits before closing.");
                for entry in TOOLS {
                    if self
                        .documents
                        .get(&entry.tool)
                        .is_some_and(documents::Document::unsaved)
                        && ui.button(entry.name).clicked()
                    {
                        review = Some(entry.tool);
                    }
                }
                ui.horizontal(|ui| {
                    discard = ui.button("Discard edits and exit").clicked();
                    p::primary(ui, t, "Keep working").clicked()
                })
                .inner
            });
            if discard || review.is_some() || modal.inner || modal.should_close() {
                self.closing = false;
            }
            if let Some(tool) = review {
                self.act(ctx, Action::Open(tool));
            }
            if discard {
                self.discard = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        if let Some(error) = &self.close_problem
            && pulse_ui::dialog(ctx, self.shell.t, "Some pins couldn't be released", |ui| {
                ui.colored_label(self.shell.t.warning, error);
                ui.label("Stay to retry Release all, or exit knowing a window may remain on top until it closes.");
                ui.horizontal(|ui| {
                    if pulse_ui::primary(ui, self.shell.t, "Stay open").clicked() {
                        return true;
                    }

                    if ui.button("Exit anyway").clicked() {
                        self.exit_anyway = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                        return true;
                    }
                    false
                })
                .inner
            })
        {
            self.close_problem = None;
            self.discard = false;
        }
        self.shell.finish(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_dispatch_is_restricted_to_embedded_workspaces() {
        for entry in TOOLS {
            assert_eq!(
                workspace(&format!("{:?}", entry.tool)).is_some(),
                entry.workspace.is_some()
            );
        }
        assert!(workspace("..\\fake.exe").is_none());
    }
}
