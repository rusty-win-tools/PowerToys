mod app;
mod tools;
mod work;

pub fn open() {
    pulse_ui::run("DevTools", app::DevTools::new);
}
