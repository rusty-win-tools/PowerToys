#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod board;
mod color;
mod desktop;
mod native;
mod screen;
mod text;

use pulse_ui::{Shell, eframe, egui::*};

fn main() {
    pulse_ui::run("PowerToys", |cc, shell| Toolbox {
        board: board::Board::new(&cc.egui_ctx),
        screen: screen::Screen::new(shell.t),
        text: text::Bench::default(),
        page: 0,
        close_problem: None,
        exit_anyway: false,
        shell,
    });
}

struct Toolbox {
    shell: Shell,
    board: board::Board,
    screen: screen::Screen,
    text: text::Bench,
    page: usize,
    close_problem: Option<String>,
    exit_anyway: bool,
}

impl eframe::App for Toolbox {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) {
            self.screen.cancel();
            if !self.exit_anyway
                && let Err(error) = self.board.release_for_exit()
            {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.page = 0;
                self.close_problem = Some(error);
            }
        }
        let old = self.page;
        for (i, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4]
            .into_iter()
            .enumerate()
        {
            if ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, key)) {
                self.page = i;
            }
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e8a9}", "Window board"),
                ("\u{e790}", "Pixel mixer"),
                ("\u{e8d2}", "Text bench"),
                ("\u{e7ad}", "Point ruler"),
            ],
            "Ctrl+1–4   Switch tool",
        );
        if old != self.page {
            self.screen.cancel();
        }
        pulse_ui::body(self.shell.t).show(ctx, |ui| {
            ScrollArea::vertical()
                .id_salt(("page", self.page))
                .auto_shrink([false, false])
                .show(ui, |ui| match self.page {
                    0 => self.board.show(ui, &mut self.shell),
                    2 => self.text.show(ui, &mut self.shell, old != self.page),
                    _ => self.screen.show(ui, &mut self.shell, self.page == 1),
                });
        });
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
        }
        self.shell.finish(ctx);
    }
}
