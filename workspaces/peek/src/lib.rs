mod archive;
mod formats;
mod media;
mod platform;
mod views;
use formats::{Content, Document};
use pulse_ui::{self as p, eframe, egui::*, native};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
};

const PAGES: [(&str, &str); 5] = [
    ("\u{e890}", "Preview"),
    ("\u{e946}", "Details"),
    ("\u{e943}", "Hex view"),
    ("\u{e8b7}", "Queue"),
    ("\u{e897}", "Quick look"),
];
enum Request {
    Load(PathBuf, Option<u32>, bool),
    Explorer(isize),
}
enum Reply {
    Loaded(Document),
    Paths(Vec<PathBuf>),
}
type Work = Arc<Mutex<Option<(u64, Request)>>>;
type Completed = Arc<p::Latest<(u64, anyhow::Result<Reply>)>>;

struct Worker {
    wake: mpsc::SyncSender<()>,
    work: Work,
    done: Completed,
}
impl Worker {
    fn new(ctx: &Context) -> Self {
        let (wake, commands) = mpsc::sync_channel(1);
        let work: Work = Arc::default();
        let done: Completed = p::Latest::new(ctx);
        let worker = Self {
            wake,
            work: work.clone(),
            done: done.clone(),
        };
        std::thread::spawn(move || {
            let _apartment = platform::Apartment::start().ok();
            let mut pdf = None;
            loop {
                if pdf.is_some() {
                    match commands.recv_timeout(std::time::Duration::from_secs(20)) {
                        Ok(()) => {}
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            pdf = None;
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                } else if commands.recv().is_err() {
                    break;
                }
                let Some((key, request)) = work.lock().unwrap().take() else {
                    continue;
                };
                let reply = match request {
                    Request::Load(path, page, hex) => {
                        formats::read(path, page, hex, &mut pdf).map(Reply::Loaded)
                    }
                    Request::Explorer(hwnd) => platform::selected(hwnd).map(Reply::Paths),
                };
                done.post((key, reply));
            }
        });
        worker
    }
}
struct Peek {
    shell: p::Shell,
    page: usize,
    worker: Worker,
    hotkey: Option<native::Hotkey>,
    hwnd: isize,
    paths: Vec<PathBuf>,
    index: usize,
    serial: u64,
    loading: bool,
    document: Option<Arc<Document>>,
    error: Option<String>,
    texture: Option<TextureHandle>,
    zoom: f32,
    player: Option<media::Player>,
    search: String,
    applied: String,
    filtered: Vec<usize>,
    hex: bool,
}
impl Peek {
    fn new(cc: &eframe::CreationContext<'_>, shell: p::Shell) -> Self {
        let hwnd = native::window(cc);
        let hotkey = native::Hotkey::register(
            &cc.egui_ctx,
            hwnd,
            native::MOD_CONTROL | native::MOD_ALT,
            32,
        )
        .ok();
        let mut app = Self {
            shell,
            hwnd,
            hotkey,
            page: 0,
            worker: Worker::new(&cc.egui_ctx),
            paths: Vec::new(),
            index: 0,
            serial: 0,
            loading: false,
            document: None,
            error: None,
            texture: None,
            zoom: 0.,
            player: None,
            search: String::new(),
            applied: String::new(),
            filtered: Vec::new(),
            hex: false,
        };
        app.open(std::env::args_os().skip(3).map(PathBuf::from).collect());
        app
    }
    fn request(&mut self, request: Request) {
        self.serial += 1;
        self.error = None;
        self.loading = true;
        self.player = None;
        if let Request::Load(_, _, hex) = &request {
            self.texture = None;
            self.document = None;
            self.hex = *hex;
            self.search.clear();
            self.applied.clear();
            self.filtered.clear();
        }
        *self.worker.work.lock().unwrap() = Some((self.serial, request));
        if let Err(mpsc::TrySendError::Disconnected(_)) = self.worker.wake.try_send(()) {
            self.loading = false;
            self.error = Some("The preview worker stopped. Restart Peek to retry.".into());
        }
    }
    fn load(&mut self, page: Option<u32>) {
        if let Some(path) = self.paths.get(self.index) {
            self.request(Request::Load(path.clone(), page, self.page == 2));
        }
    }
    fn choose(&mut self, index: usize) {
        if index >= self.paths.len() {
            return;
        }
        self.page = 0;
        self.index = index;
        self.zoom = 0.;
        self.load(None);
    }
    fn open(&mut self, mut paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if paths.len() > 256 {
            paths.truncate(256);
            self.shell.notice("Showing the first 256 items.");
        }
        if let Ok(base) = std::env::current_dir() {
            for path in &mut paths {
                if path.is_relative() {
                    *path = base.join(&*path);
                }
            }
        }
        self.paths = paths;
        self.choose(0);
    }
    fn browse(&mut self) {
        if let Some(paths) = rfd::FileDialog::new().pick_files() {
            self.open(paths);
        }
    }
    fn events(&mut self, ctx: &Context) {
        if let Some(hwnd) = self.hotkey.as_ref().and_then(native::Hotkey::take) {
            self.request(Request::Explorer(hwnd));
        }
        self.open(p::dropped(ctx));
        if let Some((id, reply)) = self.worker.done.take()
            && id == self.serial
        {
            self.loading = false;
            match reply {
                Ok(Reply::Paths(paths)) => self.open(paths),
                Ok(Reply::Loaded(mut doc)) => {
                    if let Content::Image(image) = &mut doc.body {
                        let pixels = std::mem::replace(image, ColorImage::new([0, 0], Vec::new()));
                        self.texture =
                            Some(ctx.load_texture("preview", pixels, TextureOptions::LINEAR));
                    }
                    self.document = Some(Arc::new(doc));
                }
                Err(e) => {
                    if self.document.is_some() {
                        self.shell.notice(e.to_string());
                    } else {
                        self.error = Some(format!("{e:#}"))
                    }
                }
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
            self.browse();
        }
        if !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.player = None;
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            }
            if ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
                self.choose(self.index + 1);
            }
            if self.index > 0 && ctx.input(|i| i.key_pressed(Key::ArrowLeft)) {
                self.choose(self.index - 1);
            }
        }
    }
}

impl eframe::App for Peek {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.events(ctx);
        self.shell.nav(
            ctx,
            &mut self.page,
            &PAGES,
            if self.hotkey.is_some() {
                "Ctrl+Alt+Space"
            } else {
                "Shortcut in use"
            },
        );
        if self.page != 0 {
            self.player = None;
        }
        if matches!(self.page, 0 | 2) && self.hex != (self.page == 2) && !self.paths.is_empty() {
            self.load(None);
        }
        let t = self.shell.t;
        p::body(t).show(ctx, |ui| {
            p::header(ui, PAGES[self.page].1, |ui| {
                if p::primary(ui, t, "Open files").clicked() {
                    self.browse();
                }
                if ui.button("Folder").clicked()
                    && let Some(path) = rfd::FileDialog::new().pick_folder()
                {
                    self.open(vec![path]);
                }
                if !self.paths.is_empty() && ui.button("Reload").clicked() {
                    self.load(None);
                }
            });
            if self.page == 4 || self.paths.is_empty() && !self.loading && self.error.is_none() {
                self.help(ui);
                return;
            }
            if self.page == 3 {
                self.queue(ui);
                return;
            }
            if let Some(path) = self.paths.get(self.index).cloned() {
                ui.horizontal(|ui| {
                    if self.paths.len() > 1 {
                        if ui
                            .add_enabled(self.index > 0, Button::new("Prev"))
                            .clicked()
                        {
                            self.choose(self.index - 1);
                        }
                        p::badge(ui, t, &format!("{} / {}", self.index + 1, self.paths.len()));
                        if ui
                            .add_enabled(self.index + 1 < self.paths.len(), Button::new("Next"))
                            .clicked()
                        {
                            self.choose(self.index + 1);
                        }
                    }
                    ui.add(
                        Label::new(p::section(
                            path.file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy(),
                        ))
                        .truncate(),
                    )
                    .on_hover_text(path.display().to_string());
                });
            }
            if self.loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Preparing preview");
                });
                return;
            }
            if let Some(e) = &self.error {
                p::empty(ui, t, "\u{e946}", "Preview unavailable", e);
                if self.page != 2 && !self.paths.is_empty() && ui.button("View raw bytes").clicked()
                {
                    self.page = 2;
                    self.load(None);
                }
                return;
            }
            if let Some(doc) = self.document.clone() {
                if self.page == 1 {
                    self.details(ui, &doc);
                } else {
                    self.preview(ui, &doc);
                }
            }
        });
        self.shell.finish(ctx);
    }
}
pub fn open() {
    p::run("Peek", Peek::new)
}
