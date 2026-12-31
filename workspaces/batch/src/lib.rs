mod app;
mod clock;
mod exif;
mod history;
mod plan;
mod win;

#[cfg(test)]
mod tests;

pub fn open() {
    pulse_ui::run("Batch", |cc, shell| {
        let paths = std::env::args_os().skip(3).map(Into::into).collect();
        app::Batch::new(&cc.egui_ctx, shell, paths)
    });
}
