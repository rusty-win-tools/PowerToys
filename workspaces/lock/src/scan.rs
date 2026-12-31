use crate::restart::{self, Id, Process};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet, VecDeque},
    fs,
    os::windows::fs::MetadataExt,
    path::{PathBuf, absolute},
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const MAX_FILES: usize = 10_000;
const MAX_ENTRIES: usize = 25_000;

pub struct File {
    pub path: String,
    pub users: Vec<Id>,
}

pub struct Usage {
    pub process: Process,
    pub files: Vec<usize>,
}

#[derive(Default)]
pub struct Report {
    pub files: Vec<File>,
    pub processes: BTreeMap<Id, Usage>,
    pub in_use: usize,
    pub issues: Vec<String>,
    pub issue_count: usize,
    pub stopped: bool,
}

#[derive(Clone, Copy, Default)]
pub enum Progress {
    #[default]
    Starting,
    Collecting(usize),
    Checking {
        done: usize,
        total: usize,
    },
}

impl Report {
    pub fn issue(&mut self, message: String) {
        self.issue_count += 1;
        if self.issues.len() < 32 {
            self.issues.push(message);
        }
    }

    fn collect(
        &mut self,
        roots: &[PathBuf],
        proceed: &mut impl FnMut(Progress) -> bool,
    ) -> Vec<PathBuf> {
        let mut files = BTreeSet::new();
        let mut dirs = HashSet::new();
        let mut pending = VecDeque::new();
        for root in roots {
            match absolute(root) {
                Ok(path) => pending.push_back(path),
                Err(e) => self.issue(format!("{}: {e}", root.display())),
            }
        }
        let mut visited = 0;
        let mut limited = false;
        while let Some(path) = pending.pop_front() {
            if !proceed(Progress::Collecting(files.len())) {
                self.stopped = true;
                break;
            }
            if files.len() >= MAX_FILES || visited >= MAX_ENTRIES {
                limited = true;
                break;
            }
            visited += 1;
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(e) => {
                    self.issue(format!("{}: {e}", path.display()));
                    continue;
                }
            };
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                self.issue(format!(
                    "Skipped a link or reparse point: {}",
                    path.display()
                ));
            } else if metadata.is_file() {
                files.insert(path);
            } else if metadata.is_dir() && dirs.insert(path.clone()) {
                let children = match fs::read_dir(&path) {
                    Ok(entries) => entries,
                    Err(e) => {
                        self.issue(format!("{}: {e}", path.display()));
                        continue;
                    }
                };
                for child in children {
                    if visited + pending.len() >= MAX_ENTRIES {
                        limited = true;
                        break;
                    }
                    if !proceed(Progress::Collecting(files.len())) {
                        self.stopped = true;
                        return Vec::new();
                    }
                    match child {
                        Ok(child) => pending.push_back(child.path()),
                        Err(e) => self.issue(format!("{}: {e}", path.display())),
                    }
                }
            }
        }
        if limited {
            self.issue(format!(
                "Scan limit reached ({MAX_FILES} files or {MAX_ENTRIES} entries). Choose a smaller folder."
            ));
        }
        files.into_iter().collect()
    }

    fn check_group(
        &mut self,
        paths: &[PathBuf],
        total: usize,
        proceed: &mut impl FnMut(Progress) -> bool,
    ) {
        if self.stopped
            || !proceed(Progress::Checking {
                done: self.files.len(),
                total,
            })
        {
            self.stopped = true;
            return;
        }
        let owners = match restart::query(paths) {
            Ok(owners) => owners,
            Err(e) => {
                self.issue(format!(
                    "Restart Manager could not check {} file(s) starting with {}: {e}",
                    paths.len(),
                    paths[0].display()
                ));
                return;
            }
        };
        // A batch result is a union, not a file-to-process mapping. Narrow only
        // positive groups and attribute a lock only from a single-file query.
        if !owners.is_empty() && paths.len() > 1 {
            let (left, right) = paths.split_at(paths.len() / 2);
            self.check_group(left, total, proceed);
            self.check_group(right, total, proceed);
            return;
        }
        for path in paths {
            let mut users = Vec::new();
            for info in &owners {
                let id = Id::from(info.Process);
                let usage = self.processes.entry(id).or_insert_with(|| Usage {
                    process: Process::new(info),
                    files: Vec::new(),
                });
                usage.process.add_service(info);
                if !users.contains(&id) {
                    users.push(id);
                    usage.files.push(self.files.len());
                }
            }
            self.in_use += usize::from(!users.is_empty());
            self.files.push(File {
                path: path.display().to_string(),
                users,
            });
        }
    }
}

pub fn run(roots: &[PathBuf], mut proceed: impl FnMut(Progress) -> bool) -> Report {
    let mut report = Report::default();
    let files = report.collect(roots, &mut proceed);
    for group in files.chunks(128) {
        report.check_group(group, files.len(), &mut proceed);
        if report.stopped {
            break;
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use tempfile::Builder;

    #[test]
    fn restart_manager_maps_only_held_files_and_sees_release() {
        let dir = Builder::new()
            .prefix("lock-check-")
            .tempdir_in(".")
            .unwrap();
        let sub = dir.path().join("nested");
        fs::create_dir(&sub).unwrap();
        let a = dir.path().join("first.txt");
        let b = sub.join("résumé.txt");
        let c = sub.join("untouched.txt");
        for file in [&a, &b, &c] {
            fs::write(file, b"lock test").unwrap();
        }
        let hold = |p| {
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(p)
                .unwrap()
        };
        let held = (hold(&a), hold(&b));
        let roots = [dir.path().to_owned(), b.clone()];
        let report = run(&roots, |_| true);
        assert_eq!(report.issue_count, 0, "{:?}", report.issues);
        assert_eq!(report.files.len(), 3);
        let (id, usage) = report
            .processes
            .iter()
            .find(|(id, _)| id.pid == std::process::id())
            .expect("own open files");
        assert_eq!(usage.files.len(), 2);
        assert!(usage.process.image.is_some());
        assert!(
            report
                .files
                .iter()
                .find(|f| f.path.ends_with("untouched.txt"))
                .is_some_and(|f| !f.users.contains(id))
        );
        drop(held);
        assert!(!run(&roots, |_| true).processes.contains_key(id));
    }

    #[test]
    fn incomplete_scans_are_not_clean_results() {
        let missing = Builder::new()
            .prefix("lock-missing-")
            .tempfile_in(".")
            .unwrap();
        let path = missing.path().to_owned();
        missing.close().unwrap();
        assert_eq!(run(std::slice::from_ref(&path), |_| true).issue_count, 1);
        assert!(run(&[path], |_| false).stopped);
    }
}
