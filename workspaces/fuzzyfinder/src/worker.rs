use crate::{
    scan::{Entry, Options, Progress, Scanner, Stage},
    search::{Hit, Query, Ranker},
};
use pulse_ui::{Latest, egui::Context};
use std::{
    io,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

pub enum Command {
    Start(u64, Vec<PathBuf>, Options, Query),
    Find(u64, Query),
    Stop,
}

#[derive(Default)]
pub struct Snapshot {
    pub id: u64,
    pub progress: Progress,
    pub searched: usize,
    pub matches: usize,
    pub hits: Vec<Hit>,
    pub error: Option<String>,
}

struct Engine {
    id: u64,
    scan: Scanner,
    entries: Vec<Entry>,
    cursor: usize,
    search: Result<Ranker, String>,
}

impl Engine {
    fn new() -> Self {
        Self {
            id: 0,
            scan: Scanner::new(vec![], Options::default()),
            entries: vec![],
            cursor: 0,
            search: Ranker::new(Query::default()),
        }
    }

    fn handle(&mut self, command: Command) {
        let (id, query) = match command {
            Command::Start(id, roots, options, query) => {
                self.entries.clear();
                self.scan = Scanner::new(roots, options);
                (id, query)
            }
            Command::Find(id, query) => (id, query),
            Command::Stop => {
                if self.scan.progress.stage == Stage::Scanning {
                    self.scan.finish(Stage::Cancelled);
                }
                return;
            }
        };
        self.id = id;
        self.cursor = 0;
        self.search = Ranker::new(query);
    }

    fn busy(&self) -> bool {
        self.scan.progress.stage == Stage::Scanning || self.cursor < self.entries.len()
    }

    fn step(&mut self) {
        if self.cursor == self.entries.len()
            && let Some(entry) = self.scan.step()
        {
            self.entries.push(entry);
        }
        if let Ok(search) = &mut self.search {
            if let Some(entry) = self.entries.get(self.cursor) {
                search.add(entry);
                self.cursor += 1;
            }
        } else {
            self.cursor = self.entries.len();
        }
    }

    fn snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot {
            id: self.id,
            progress: self.scan.progress.clone(),
            searched: self.cursor,
            ..Default::default()
        };
        match &self.search {
            Ok(rank) => {
                snapshot.matches = rank.matches;
                snapshot.hits = rank.results();
            }
            Err(message) => snapshot.error = Some(message.clone()),
        }
        snapshot
    }
}

pub struct Worker {
    pub commands: mpsc::Sender<Command>,
    pub updates: Arc<Latest<Snapshot>>,
}

impl Worker {
    pub fn spawn(ctx: &Context) -> io::Result<Self> {
        let (commands, input) = mpsc::channel();
        let updates = Latest::new(ctx);
        let out = updates.clone();
        thread::Builder::new()
            .name("Folder index".into())
            .spawn(move || {
                let mut engine = Engine::new();
                let mut last = Instant::now();
                loop {
                    let command = if engine.busy() {
                        match input.try_recv() {
                            Ok(c) => Some(c),
                            Err(mpsc::TryRecvError::Empty) => None,
                            Err(mpsc::TryRecvError::Disconnected) => return,
                        }
                    } else {
                        let Ok(c) = input.recv() else { return };
                        Some(c)
                    };
                    if let Some(c) = command {
                        engine.handle(c);
                        for c in input.try_iter() {
                            engine.handle(c);
                        }
                    }
                    let start = Instant::now();
                    while engine.busy() && start.elapsed() < Duration::from_millis(12) {
                        engine.step();
                    }
                    if !engine.busy() || last.elapsed() >= Duration::from_millis(120) {
                        out.post(engine.snapshot());
                        last = Instant::now();
                    }
                }
            })?;
        Ok(Self { commands, updates })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fixture::Fixture, search::Kind};
    use std::fs;

    #[test]
    fn index_nested_roots_ignore_rules_and_refine_without_rescanning() {
        let dir = Fixture::new();
        let src = dir.path.join("src");
        let other = dir.path.join("other");
        fs::create_dir_all(src.join("target")).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(dir.path.join(".gitignore"), "*.tmp\n!keep.tmp\n").unwrap();
        fs::write(src.join(".ignore"), "draft.rs\n").unwrap();
        for name in ["main.rs", "draft.rs", ".dot", "target\\artifact.rs"] {
            fs::write(src.join(name), "test").unwrap();
        }
        for name in ["other\\README.md", "skip.tmp", "keep.tmp"] {
            fs::write(dir.path.join(name), "test").unwrap();
        }
        let mut engine = Engine::new();
        engine.handle(Command::Start(
            1,
            vec![dir.path.clone(), other, dir.path.join("missing")],
            Options::default(),
            Query::default(),
        ));
        while engine.busy() {
            engine.step()
        }
        let all = engine.snapshot();
        assert_eq!(all.progress.errors, 1, "{:?}", all.progress.issues);
        assert_eq!(all.progress.files, 3);
        assert_eq!(all.matches, 5);
        assert!(
            all.hits
                .iter()
                .any(|h| h.entry.name() == "README.md" && h.entry.root == 1)
        );
        fs::remove_file(src.join("main.rs")).unwrap();
        engine.handle(Command::Find(
            2,
            Query {
                text: "src/mrs".into(),
                include: "src/**;*.TXT".into(),
                exclude: "*.md".into(),
                kind: Kind::Files,
                ..Default::default()
            },
        ));
        while engine.busy() {
            engine.step()
        }
        let filtered = engine.snapshot();
        assert_eq!(filtered.matches, 1);
        assert_eq!(filtered.hits[0].entry.name(), "main.rs");
        assert_eq!(filtered.id, 2);
    }

    #[test]
    fn stop_preserves_partial_index_and_new_search_replaces_invalid_glob() {
        let dir = Fixture::new();
        for name in ["first", "second", "third"] {
            fs::write(dir.path.join(name), "text").unwrap();
        }
        let mut engine = Engine::new();
        engine.handle(Command::Start(
            1,
            vec![dir.path.clone()],
            Options::default(),
            Query::default(),
        ));
        engine.step();
        engine.step();
        engine.handle(Command::Stop);
        assert!(!engine.busy());
        let stopped = engine.snapshot();
        assert_eq!(stopped.progress.stage, Stage::Cancelled);
        assert_eq!(stopped.matches, 1);
        engine.handle(Command::Find(
            2,
            Query {
                exclude: "[".into(),
                ..Default::default()
            },
        ));
        assert!(engine.snapshot().error.is_some());
        engine.handle(Command::Find(3, Query::default()));
        while engine.busy() {
            engine.step()
        }
        assert_eq!(engine.snapshot().matches, 1);
    }

    #[test]
    fn rescanning_with_broader_options_never_enters_directory_links() {
        let dir = Fixture::new();
        let root = dir.path.join("chosen");
        let elsewhere = dir.path.join("elsewhere");
        fs::create_dir_all(root.join("build")).unwrap();
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("outside.txt"), b"fixture").unwrap();
        fs::write(root.join(".hidden"), b"fixture").unwrap();
        fs::write(root.join("build").join("artifact"), b"fixture").unwrap();
        fs::write(root.join("shortcut.lnk"), b"fixture").unwrap();
        let alias = root.join("link");
        let created = std::os::windows::fs::symlink_dir(&elsewhere, &alias).is_ok();
        let mut engine = Engine::new();
        engine.handle(Command::Start(
            1,
            vec![root.clone()],
            Options::default(),
            Query::default(),
        ));
        while engine.busy() {
            engine.step();
        }
        assert_eq!(engine.snapshot().matches, 0);
        let mut roots = vec![root];
        if created {
            roots.push(alias);
        }
        let options = Options {
            include_hidden: true,
            ignore_build: false,
            use_ignores: false,
        };
        engine.handle(Command::Start(2, roots, options, Query::default()));
        while engine.busy() {
            engine.step();
        }
        let result = engine.snapshot();
        assert_eq!(result.progress.files, 2);
        assert_eq!(result.progress.folders, 1);
        assert_eq!(result.progress.errors, usize::from(created));
        assert!(
            !result
                .hits
                .iter()
                .any(|hit| hit.entry.name() == "outside.txt")
        );
    }
}
