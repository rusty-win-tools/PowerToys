mod windows;

use crate::{Assignments, desktop::Window, project, restore};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::{ErrorKind, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

pub const FILE: &str = "favorites-v1.dat";
pub const MAX_FAVORITES: usize = 64;
pub const MAX_LABEL: usize = 48;
const MAX_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Favorite {
    pub label: String,
    path: String,
    sha256: [u8; 32],
}

fn inspect(path: &Path) -> Result<(File, [u8; 32]), String> {
    let mut file = restore::local_file(path)?;
    let digest = windows::fingerprint(&mut file)?;
    Ok((file, digest))
}

impl Favorite {
    pub fn pick(owner: isize) -> Result<Option<Self>, String> {
        let Some(path) = restore::pick_favorite(owner)? else {
            return Ok(None);
        };
        let (_, sha256) = inspect(&path)?;
        let label = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .trim()
            .chars()
            .take(MAX_LABEL)
            .collect();
        Ok(Some(Self {
            label,
            path: path.to_string_lossy().into_owned(),
            sha256,
        }))
    }

    pub fn path(&self) -> &Path {
        Path::new(&self.path)
    }
}

// This pending review can neither be deserialized nor used as a project
// approval. Only the separate Launch once action consumes it.
pub struct Review(Favorite);

impl Review {
    pub fn prepare(app: Favorite) -> Result<Self, String> {
        let review = Self(app);
        review.locked_file()?;
        Ok(review)
    }

    pub fn app(&self) -> &Favorite {
        &self.0
    }

    pub fn locked_file(&self) -> Result<File, String> {
        self.check(inspect, restore::running)
    }

    fn check<T>(
        &self,
        inspect: impl FnOnce(&Path) -> Result<(T, [u8; 32]), String>,
        running: impl FnOnce(&str) -> Result<bool, String>,
    ) -> Result<T, String> {
        let (guard, digest) = inspect(self.0.path())?;
        if digest != self.0.sha256 {
            return Err(
                "This application changed. Edit the favorite and choose its trusted .exe again."
                    .into(),
            );
        }
        if running(&self.0.path.to_lowercase())? {
            return Err(
                "Already running. Switch to an open window or check the app in the background."
                    .into(),
            );
        }
        Ok(guard)
    }
}

fn validate(entries: &[Favorite]) -> Result<(), String> {
    if entries.len() > MAX_FAVORITES {
        return Err(format!("Save up to {MAX_FAVORITES} favorites."));
    }
    let mut paths = BTreeSet::new();
    let mut labels = BTreeSet::new();
    for app in entries {
        if !project::launchable(&app.path) {
            return Err("Invalid favorite application path.".into());
        }
        if !paths.insert(app.path.to_lowercase()) {
            return Err("That application is already a favorite.".into());
        }
        let label = &app.label;
        if label.is_empty()
            || label != label.trim()
            || label.chars().count() > MAX_LABEL
            || label.contains(project::hidden)
            || !labels.insert(label.to_lowercase())
        {
            return Err(format!(
                "Use a unique label of 1–{MAX_LABEL} visible characters."
            ));
        }
    }
    Ok(())
}

fn decode(bytes: &[u8]) -> Result<Vec<Favorite>, String> {
    if bytes.len() > MAX_BYTES {
        return Err("Favorites exceed the size limit.".into());
    }
    let entries: Vec<Favorite> =
        serde_json::from_slice(bytes).map_err(|_| "Unrecognized favorites data.")?;
    validate(&entries)?;
    Ok(entries)
}

fn read(dir: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir.join(FILE))
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Favorites must be a regular local file.".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err("Unexpected favorites file size.".into());
    }
    Ok(Some(bytes))
}

#[derive(Default)]
pub struct Library {
    entries: Vec<Favorite>,
    saved: Option<Vec<u8>>,
}

impl Library {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let saved = read(dir)?;
        let entries = match &saved {
            Some(data) => decode(&windows::protect(data, false)?)?,
            None => Vec::new(),
        };
        Ok(Self { entries, saved })
    }

    pub fn entries(&self) -> &[Favorite] {
        &self.entries
    }

    pub fn unchanged(&self, dir: &Path) -> Result<(), String> {
        if self.saved != read(dir)? {
            return Err("Favorites changed on disk. Reload before continuing.".into());
        }
        Ok(())
    }

    pub fn save(
        &mut self,
        dir: &Path,
        old: Option<usize>,
        replacement: Option<(usize, Favorite)>,
    ) -> Result<(), String> {
        self.unchanged(dir)?;
        self.change(old, replacement, |bytes| {
            let protected = windows::protect(bytes, true)?;
            if protected.len() > MAX_BYTES {
                return Err("Favorites exceed the size limit.".into());
            }
            pulse_ui::save(&dir.join(FILE), &protected).map_err(|e| e.to_string())?;
            Ok(protected)
        })
    }

    fn change(
        &mut self,
        old: Option<usize>,
        replacement: Option<(usize, Favorite)>,
        write: impl FnOnce(&[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<(), String> {
        let mut next = self.entries.clone();
        if let Some(index) = old {
            next.remove(index);
        }
        if let Some((index, app)) = replacement {
            next.insert(index, app);
        }
        validate(&next)?;
        let bytes = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        self.saved = Some(write(&bytes)?);
        self.entries = next;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub favorite: usize,
    pub window: Option<usize>,
}

pub fn search(
    favorites: &[Favorite],
    windows: &[Window],
    groups: &Assignments,
    query: &str,
) -> Vec<Hit> {
    let query = query.to_lowercase();
    let mut hits = Vec::new();
    for (favorite, app) in favorites.iter().enumerate() {
        let key = app.path.to_lowercase();
        let label = app.label.to_lowercase();
        let group = groups
            .get(&key)
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        let remaining: Vec<_> = query
            .split_whitespace()
            .filter(|q| !label.contains(q) && !key.contains(q) && !group.contains(q))
            .collect();
        let mut open = false;
        let first = hits.len();
        for (index, w) in windows.iter().enumerate().filter(|(_, w)| w.key == key) {
            open = true;
            if remaining.iter().all(|q| w.search.contains(q)) {
                hits.push(Hit {
                    favorite,
                    window: Some(index),
                });
            }
        }
        // An open app with no matching *title* is not a missing app.
        if open {
            hits[first..].sort_by_key(|hit| !windows[hit.window.unwrap()].here);
        } else if remaining.is_empty() {
            hits.push(Hit {
                favorite,
                window: None,
            });
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDITOR: &str = r"C:\Demo Tools\Editor.exe";
    const DRAW: &str = r"C:\Studio\Draw.exe";

    fn app(label: &str, path: &str) -> Favorite {
        Favorite {
            label: label.into(),
            path: path.into(),
            sha256: [7; 32],
        }
    }

    fn window(id: isize, path: &str, title: &str, here: bool) -> Window {
        Window {
            handle: id,
            pid: id as u32,
            title: title.into(),
            class: "DesktopApp".into(),
            app: "Application".into(),
            key: path.to_lowercase(),
            screen: "Display 1".into(),
            desktop: "Desktop".into(),
            here,
            minimized: true,
            search: format!("{title} Display 1").to_lowercase(),
        }
    }

    #[test]
    fn switches_to_matching_instances_and_only_offers_review_when_missing() {
        let apps = [app("Write", EDITOR), app("Paint", DRAW)];
        let windows = [
            window(2, EDITOR, "Budget", false),
            window(3, r"C:\Other\Draw.exe", "Sketch", true),
            window(4, EDITOR, "Notes", true),
        ];
        let groups = Assignments::from([(EDITOR.to_lowercase(), "Client".into())]);
        let notes = Hit {
            favorite: 0,
            window: Some(2),
        };
        let budget = Hit {
            favorite: 0,
            window: Some(0),
        };
        let missing = Hit {
            favorite: 1,
            window: None,
        };
        assert_eq!(
            search(&apps, &windows, &groups, ""),
            [notes, budget, missing]
        );
        assert_eq!(
            search(&apps, &windows, &groups, " EDIt cli WRITE notes "),
            [notes]
        );
        assert_eq!(search(&apps, &windows, &groups, "studio pai"), [missing]);
        assert!(search(&apps, &windows, &groups, "budget notes").is_empty());
        assert!(search(&apps, &windows, &groups, "draw sketch").is_empty());
    }

    #[test]
    fn changed_or_unreadable_apps_and_late_running_copies_fail_closed() {
        let review = Review(app("Write", EDITOR));
        let inspect = |path: &Path| {
            assert_eq!(path, Path::new(EDITOR));
            Ok(((), [7; 32]))
        };
        assert!(
            review
                .check(inspect, |key| {
                    assert_eq!(key, EDITOR.to_lowercase());
                    Ok(false)
                })
                .is_ok()
        );
        assert!(review.check(inspect, |_| Ok(true)).is_err());
        assert!(
            review
                .check(inspect, |_| Err("cannot enumerate".into()))
                .is_err()
        );
        assert!(review.check(|_| Ok(((), [9; 32])), |_| Ok(false)).is_err());
        assert!(
            review
                .check::<()>(|_| Err("redirected".into()), |_| Ok(false))
                .is_err()
        );
    }

    #[test]
    fn edits_preserve_order_and_failed_writes_keep_the_last_saved_list() {
        let mut library = Library::default();
        let write = |bytes: &[u8]| Ok(bytes.to_vec());
        let mut editor = app("Write", EDITOR);
        let draw = app("Paint", DRAW);
        library
            .change(None, Some((0, editor.clone())), write)
            .unwrap();
        library
            .change(None, Some((1, draw.clone())), write)
            .unwrap();
        editor.label = "Journal".into();
        library
            .change(Some(0), Some((1, editor.clone())), write)
            .unwrap();
        let bytes = library.saved.clone().unwrap();
        assert_eq!(decode(&bytes).unwrap(), [draw, editor.clone()]);
        assert!(
            library
                .change(Some(0), None, |_| Err("write failed".into()))
                .is_err()
        );
        assert_eq!(library.saved.as_ref(), Some(&bytes));
        assert_eq!(library.entries(), decode(&bytes).unwrap());
        library.change(Some(0), None, write).unwrap();
        assert_eq!(library.entries(), [editor]);
    }

    #[test]
    fn untrusted_lists_cannot_add_commands_approval_or_ambiguous_paths() {
        let editor = app("Write", EDITOR);
        for name in ["approved", "command", "arguments", "uri"] {
            let mut value = serde_json::to_value([&editor]).unwrap();
            value[0][name] = true.into();
            assert!(decode(&serde_json::to_vec(&value).unwrap()).is_err());
        }
        for path in [
            r"\\server\share\app.exe",
            r"\\?\C:\App.exe",
            "https://example.invalid/App.exe",
            r"tools\app.exe",
            r"C:\Tools\..\app.exe",
            r"C:\Tools\app.exe --file doc.exe",
            r"C:\Tools\app.exe:stream.exe",
            r"C:\Tools\app.exe.lnk",
            r"C:\Tools\script.ps1",
            r"C:\Tools\NUL.exe",
            r"C:\Tools\cMd.EXE",
            r"C:\Tools\pwsh.exe",
            r"C:\Tools\wscript.exe",
            r"C:\Tools\wsl.exe",
            "C:\\Tools\\foo\u{202d}.exe",
        ] {
            let bytes = serde_json::to_vec([app("Unsafe", path)].as_slice()).unwrap();
            assert!(decode(&bytes).is_err(), "{path}");
        }
        assert!(validate(&[editor.clone(), app("Other", &EDITOR.to_lowercase())]).is_err());
        assert!(validate(&[editor.clone(), app("WRITE", DRAW)]).is_err());
        assert!(validate(&[app("Hidden\nname", EDITOR)]).is_err());
        assert!(validate(&vec![editor; MAX_FAVORITES + 1]).is_err());
        let mut oversized = b"[]".to_vec();
        oversized.resize(MAX_BYTES + 1, b' ');
        assert!(decode(&oversized).is_err());
        assert!(decode(b"[").is_err());
    }
}
