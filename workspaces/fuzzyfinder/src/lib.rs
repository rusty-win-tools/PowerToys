mod local;
mod preview;
mod scan;
mod search;
mod views;
mod worker;

use preview::{Action, Files, Preview};
use pulse_ui::{
    Shell, eframe,
    egui::{Context, Event, Id, Key, Modifiers},
};
use scan::{Entry, Options, Stage};
use search::Query;
use std::path::PathBuf;
use worker::{Command, Snapshot, Worker};

pub fn open() {
    pulse_ui::run("FuzzyFinder", |cc, shell| Finder::new(&cc.egui_ctx, shell));
}

const FIND: usize = 0;
const FOLDERS: usize = 1;
const MAX_ROOTS: usize = 32;

struct Finder {
    shell: Shell,
    page: usize,
    roots: Vec<PathBuf>,
    options: Options,
    worker: Option<Worker>,
    files: Option<Files>,
    failure: Option<String>,
    query: Query,
    revision: u64,
    snapshot: Snapshot,
    selected: usize,
    pinned: bool,
    jump: bool,
    focus_search: bool,
    show_preview: bool,
    requested: Option<PathBuf>,
    preview: Option<Preview>,
    fresh_preview: bool,
}

impl Finder {
    fn new(ctx: &Context, shell: Shell) -> Self {
        let worker = Worker::spawn(ctx);
        let files = Files::spawn(ctx);
        let failure = worker
            .as_ref()
            .err()
            .or(files.as_ref().err())
            .map(|err| format!("Cannot start a worker: {err}. Restart Fuzzy Finder to retry."));
        Self {
            shell,
            page: FIND,
            roots: vec![],
            options: Options::default(),
            failure,
            worker: worker.ok(),
            files: files.ok(),
            snapshot: Snapshot::default(),
            query: Query::default(),
            revision: 0,
            selected: 0,
            pinned: false,
            jump: false,
            focus_search: true,
            show_preview: true,
            requested: None,
            preview: None,
            fresh_preview: false,
        }
    }

    fn send(&mut self, command: Command) {
        if let Some(w) = &self.worker
            && w.commands.send(command).is_err()
        {
            self.failure = Some("Index stopped. Restart Fuzzy Finder to retry.".into());
        }
    }

    fn request(&mut self, action: Action) {
        if let Some(files) = &self.files
            && files.actions.send(action).is_err()
        {
            self.failure = Some("File service stopped. Restart Fuzzy Finder to retry.".into());
        }
    }

    fn pick(&mut self) {
        if let Some(roots) = rfd::FileDialog::new()
            .set_title("Choose local folders")
            .pick_folders()
        {
            self.add(roots);
        }
    }

    fn add(&mut self, roots: Vec<PathBuf>) {
        let old = self.roots.len();
        let mut skipped = 0;
        for path in roots {
            if self.roots.len() == MAX_ROOTS
                || local::drive(&path).is_err()
                || self
                    .roots
                    .iter()
                    .any(|r| r.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
            {
                skipped += 1;
            } else {
                self.roots.push(path);
            }
        }
        if skipped > 0 {
            self.shell.notice(format!(
                "Skipped {skipped}. Choose up to {MAX_ROOTS} distinct local folders."
            ));
        }
        if self.roots.len() != old {
            self.page = FIND;
            self.focus_search = true;
            self.refresh(true);
        }
    }

    fn refresh(&mut self, rescan: bool) {
        self.revision += 1;
        self.selected = 0;
        self.pinned = false;
        self.jump = true;
        self.snapshot.hits.clear();
        self.snapshot.error = None;
        self.snapshot.matches = 0;
        self.snapshot.searched = 0;
        if rescan {
            self.snapshot.progress = Default::default();
            self.requested = None;
            self.preview = None;
            self.request(Action::Preview(None));
            self.send(Command::Start(
                self.revision,
                self.roots.clone(),
                self.options,
                self.query.clone(),
            ));
        } else {
            self.send(Command::Find(self.revision, self.query.clone()));
        }
    }

    fn entry(&self) -> Option<&Entry> {
        self.snapshot.hits.get(self.selected).map(|h| &h.entry)
    }

    fn location(&self, entry: &Entry) -> PathBuf {
        self.roots[entry.root].join(entry.relative.as_ref())
    }

    fn copy(&mut self, ctx: &Context) {
        if let Some(entry) = self.entry() {
            ctx.copy_text(self.location(entry).to_string_lossy().into_owned());
            self.shell.notice("Full path copied.");
        }
    }

    fn reveal(&mut self) {
        if let Some(entry) = self.entry() {
            self.request(Action::Reveal(self.location(entry), entry.directory));
        }
    }

    fn receive(&mut self) {
        if let Some(next) = self.worker.as_ref().and_then(|w| w.updates.take())
            && next.id == self.revision
        {
            if self.pinned
                && let Some(entry) = self.entry()
            {
                if let Some(index) = next.hits.iter().position(|h| h.entry == *entry) {
                    self.jump |= index != self.selected;
                    self.selected = index;
                } else {
                    self.pinned = false;
                    self.selected = 0;
                    self.jump = true;
                }
            }
            self.snapshot = next;
        }
        if let Some(files) = &self.files {
            if let Some(message) = files.notices.take() {
                self.shell.notice(message);
            }
            if let Some(preview) = files.preview.take()
                && self.requested.as_ref() == Some(&preview.path)
            {
                self.preview = Some(preview);
                self.fresh_preview = true;
            }
        }
    }

    fn update_preview(&mut self) {
        let desired = self
            .entry()
            .filter(|entry| self.show_preview && self.page == FIND && !entry.directory)
            .map(|e| self.location(e));
        if desired != self.requested {
            self.preview = None;
            self.requested = desired.clone();
            self.request(Action::Preview(desired));
        }
    }

    fn keys(&mut self, ctx: &Context) {
        let key = |mods, key| ctx.input_mut(|i| i.consume_key(mods, key));
        if key(Modifiers::CTRL, Key::O) {
            self.pick();
        }
        if key(Modifiers::NONE, Key::F5) && !self.roots.is_empty() {
            self.refresh(true);
        }
        if key(Modifiers::CTRL, Key::F) {
            self.page = FIND;
            self.focus_search = true;
        }
        if self.page != FIND {
            if key(Modifiers::NONE, Key::Escape) {
                self.page = FIND;
                self.focus_search = true;
            }
            return;
        }
        if key(Modifiers::NONE, Key::F4) {
            self.show_preview = !self.show_preview;
        }
        let copy = ctx.input_mut(|input| {
            let shortcut = input.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::C);
            let before = input.events.len();
            if input.modifiers.ctrl && input.modifiers.shift {
                input.events.retain(|e| !matches!(e, Event::Copy));
            }
            shortcut || before != input.events.len()
        });
        if copy {
            self.copy(ctx);
        }
        if key(Modifiers::NONE, Key::Escape) {
            self.query = Query::default();
            self.focus_search = true;
            self.refresh(false);
        }
        if self.snapshot.hits.is_empty() {
            return;
        }
        let focus = ctx.memory(|m| m.focused());
        if focus.is_some() && focus != Some(Id::new("query")) {
            return;
        }
        let last = self.snapshot.hits.len() - 1;
        let index = if key(Modifiers::NONE, Key::ArrowUp) {
            self.selected.saturating_sub(1)
        } else if key(Modifiers::NONE, Key::ArrowDown) {
            self.selected + 1
        } else if key(Modifiers::NONE, Key::PageUp) {
            self.selected.saturating_sub(6)
        } else if key(Modifiers::NONE, Key::PageDown) {
            self.selected + 6
        } else if key(Modifiers::CTRL, Key::Home) {
            0
        } else if key(Modifiers::CTRL, Key::End) {
            last
        } else {
            if key(Modifiers::NONE, Key::Enter) {
                self.reveal();
            }
            return;
        };
        self.selected = index.min(last);
        self.jump = true;
        self.pinned = true;
    }
}

impl eframe::App for Finder {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.receive();
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e721}", "Find"),
                ("\u{e8b7}", "Folders"),
                ("\u{e897}", "Shortcuts"),
            ],
            "Ctrl+F   Search\nCtrl+O   Add folders\nF5            Rescan",
        );
        let dropped = pulse_ui::dropped(ctx);
        if !dropped.is_empty() {
            self.add(dropped);
        }
        self.keys(ctx);
        pulse_ui::body(self.shell.t).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            if let Some(error) = &self.failure {
                ui.colored_label(self.shell.t.danger, error);
            }
            match self.page {
                FIND => self.find(ui),
                FOLDERS => self.folders(ui),
                _ => self.shortcuts(ui),
            }
        });
        self.update_preview();
        self.shell.finish(ctx);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if self.snapshot.progress.stage == Stage::Scanning {
            self.send(Command::Stop);
        }
    }
}

#[cfg(test)]
mod fixture {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    pub struct Fixture {
        pub path: PathBuf,
    }

    impl Fixture {
        pub fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("src")
                .join(format!(
                    ".finder-test-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
            fs::create_dir(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.path).unwrap();
        }
    }
}
