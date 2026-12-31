use crate::local;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    fs::{self, File, ReadDir},
    io::{self, Read},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};

const MAX_ITEMS: usize = 500_000;
const MAX_NAMES: usize = 96 * 1024 * 1024;
const MAX_DEPTH: usize = 96;
const MAX_RULE_BYTES: u64 = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub include_hidden: bool,
    pub ignore_build: bool,
    pub use_ignores: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            include_hidden: false,
            ignore_build: true,
            use_ignores: true,
        }
    }
}

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd, Debug)]
pub struct Entry {
    pub relative: Arc<str>,
    pub root: usize,
    pub directory: bool,
}

impl Entry {
    pub fn name(&self) -> &str {
        self.relative.rsplit('\\').next().unwrap_or_default()
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Stage {
    #[default]
    Scanning,
    Ready,
    Cancelled,
    Limited,
}

#[derive(Default, Clone)]
pub struct Progress {
    pub stage: Stage,
    pub files: usize,
    pub folders: usize,
    pub skipped: usize,
    pub errors: usize,
    pub issues: Vec<String>,
}

impl Progress {
    pub fn count(&self) -> usize {
        self.files + self.folders
    }

    fn issue(&mut self, path: &Path, reason: impl std::fmt::Display) {
        self.errors += 1;
        if self.issues.len() < 12 {
            self.issues.push(format!("{} — {reason}", path.display()));
        }
    }
}

struct Folder {
    _guard: File,
    entries: ReadDir,
    rules: Option<Gitignore>,
    path: PathBuf,
}

fn ignored_name(name: &str, directory: bool, options: Options) -> bool {
    let is = |list: &[&str]| list.iter().any(|s| s.eq_ignore_ascii_case(name));
    if is(&[
        ".git",
        ".hg",
        ".svn",
        "$Recycle.Bin",
        "System Volume Information",
    ]) {
        return true;
    }
    if !directory {
        return name.rsplit_once('.').is_some_and(|(_, extension)| {
            ["lnk", "url", "website", "scf", "search-ms", "library-ms"]
                .iter()
                .any(|s| s.eq_ignore_ascii_case(extension))
        });
    }
    options.ignore_build
        && is(&[
            "node_modules",
            "target",
            "__pycache__",
            ".venv",
            "venv",
            ".cache",
            ".gradle",
            ".next",
            ".nuxt",
            ".vs",
            "dist",
            "build",
            "obj",
        ])
}

fn read_rules(path: &Path, progress: &mut Progress) -> Option<Gitignore> {
    let mut rules = GitignoreBuilder::new(path);
    let mut has_rules = false;
    for filename in [".gitignore", ".ignore"] {
        let source = path.join(filename);
        let file = match local::open(&source, false, true) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                progress.issue(&source, e);
                continue;
            }
        };
        let mut text = String::new();
        if let Err(e) = file.take(MAX_RULE_BYTES + 1).read_to_string(&mut text) {
            progress.issue(&source, e);
            continue;
        }
        if text.len() as u64 > MAX_RULE_BYTES || text.lines().count() > 1024 {
            progress.issue(&source, "Skipped ignore file over 64 KiB or 1,024 lines.");
            continue;
        }
        for line in text.trim_start_matches('\u{feff}').lines() {
            match rules.add_line(None, line) {
                Ok(_) => has_rules = true,
                Err(e) => progress.issue(&source, e),
            }
        }
    }
    if !has_rules {
        return None;
    }
    match rules.build() {
        Ok(rules) => Some(rules),
        Err(e) => {
            progress.issue(path, e);
            None
        }
    }
}

pub struct Scanner {
    pub progress: Progress,
    roots: Vec<PathBuf>,
    next_root: usize,
    options: Options,
    parents: Vec<File>,
    stack: Vec<Folder>,
    name_bytes: usize,
}

impl Scanner {
    pub fn new(roots: Vec<PathBuf>, options: Options) -> Self {
        Self {
            progress: Progress::default(),
            roots,
            options,
            next_root: 0,
            parents: Vec::new(),
            stack: Vec::new(),
            name_bytes: 0,
        }
    }

    pub fn finish(&mut self, stage: Stage) {
        self.progress.stage = stage;
        self.stack.clear();
        self.parents.clear();
    }

    fn enter(&mut self, path: &Path) -> io::Result<()> {
        if self.stack.len() >= MAX_DEPTH {
            return Err(io::Error::other(
                "Depth limit (96). Choose a narrower folder.",
            ));
        }
        let guard = local::open(path, true, false)?;
        let entries = fs::read_dir(path)?;
        let rules = if self.options.use_ignores {
            read_rules(path, &mut self.progress)
        } else {
            None
        };
        self.stack.push(Folder {
            _guard: guard,
            entries,
            rules,
            path: path.to_owned(),
        });
        Ok(())
    }

    fn ignored(&self, path: &Path, directory: bool) -> bool {
        for rules in self
            .stack
            .iter()
            .rev()
            .filter_map(|folder| folder.rules.as_ref())
        {
            let decision = rules.matched(path, directory);
            if !decision.is_none() {
                return decision.is_ignore();
            }
        }
        false
    }

    // Advance by at most one directory entry, even in a huge excluded subtree.
    pub fn step(&mut self) -> Option<Entry> {
        if self.progress.stage != Stage::Scanning {
            return None;
        }
        if self.progress.count() >= MAX_ITEMS || self.name_bytes >= MAX_NAMES {
            self.finish(Stage::Limited);
            return None;
        }
        let Some(folder) = self.stack.last_mut() else {
            self.parents.clear();
            let Some(path) = self.roots.get(self.next_root).cloned() else {
                self.finish(Stage::Ready);
                return None;
            };
            self.next_root += 1;
            match local::parents(&path) {
                Ok(guards) => {
                    self.parents = guards;
                    if let Err(e) = self.enter(&path) {
                        self.progress.issue(&path, e);
                    }
                }
                Err(e) => self.progress.issue(&path, e),
            }
            return None;
        };
        let entry = match folder.entries.next() {
            None => {
                self.stack.pop();
                return None;
            }
            Some(Err(e)) => {
                self.progress.issue(&folder.path, e);
                return None;
            }
            Some(Ok(entry)) => entry,
        };
        let path = entry.path();
        let info = match entry.metadata() {
            Ok(info) => info,
            Err(e) => {
                self.progress.issue(&path, e);
                return None;
            }
        };
        let attrs = info.file_attributes();
        let name = entry.file_name();
        let text = name.to_string_lossy();
        let directory = info.is_dir();
        if !local::permitted(attrs)
            || !local::valid_name(&name)
            || (!directory && !info.is_file())
            || attrs & FILE_ATTRIBUTE_SYSTEM != 0
            || (!self.options.include_hidden
                && (attrs & FILE_ATTRIBUTE_HIDDEN != 0 || text.starts_with('.')))
            || ignored_name(&text, directory, self.options)
            || self.ignored(&path, directory)
        {
            self.progress.skipped += 1;
            return None;
        }
        let root = self.next_root - 1;
        let relative = path.strip_prefix(&self.roots[root]).ok()?.to_str()?;
        if directory {
            // Nested roots own their subtree; keep the folder itself searchable here.
            if !self
                .roots
                .iter()
                .any(|r| r.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
                && let Err(e) = self.enter(&path)
            {
                self.progress.issue(&path, e);
            }
            self.progress.folders += 1;
        } else {
            self.progress.files += 1;
        }
        self.name_bytes += relative.len();
        Some(Entry {
            root,
            relative: relative.into(),
            directory,
        })
    }
}
