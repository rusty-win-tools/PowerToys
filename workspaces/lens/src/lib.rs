mod app;
mod capture;
mod extract;
mod ocr;
mod source;

pub fn open() {
    pulse_ui::run("Lens", app::Lens::new);
}
