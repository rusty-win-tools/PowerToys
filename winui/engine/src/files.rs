use super::{confirmed, field, images, quick_preview, requested};
use anyhow::{Context, Result, bail, ensure};
use rusty_powertoys_engine::{
    clock, history, local,
    plan::{self, Format, Group, Rule, Step},
    restart, scan, search, win,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512};
use std::{
    collections::{HashSet, VecDeque},
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub fn check(path: &Path, folder: bool) -> Result<File> {
    ensure!(
        crate::store::local(path),
        "Choose an absolute local drive path."
    );
    let _parents = local::parents(path)?;
    local::open(path, folder, false)
        .context("Use a real local file or folder, not a link or offline placeholder.")
}

pub fn paths(request: &Value, max: usize, folders: bool) -> Result<Vec<PathBuf>> {
    let list: Vec<PathBuf> =
        serde_json::from_value(request["paths"].clone()).context("Choose local inputs.")?;
    ensure!(
        (1..=max).contains(&list.len()),
        "Choose between 1 and {max} inputs."
    );
    let mut seen = HashSet::new();
    for (i, path) in list.iter().enumerate() {
        ensure!(
            seen.insert(path.to_string_lossy().to_uppercase()),
            "Remove duplicate selections."
        );
        check(path, folders).with_context(|| format!("Input {} is not available", i + 1))?;
    }
    Ok(list)
}

pub fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let _parents = local::parents(path)?;
    let file = local::open(path, false, true)?;
    ensure!(
        file.metadata()?.len() <= limit as u64,
        "File exceeds the {} KiB limit.",
        limit / 1024
    );
    let mut data = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() <= limit,
        "File grew while reading; choose it again."
    );
    Ok(data)
}

pub fn write_new(request: &Value, data: &[u8], extensions: &[&str]) -> Result<Value> {
    confirmed(request)?;
    let folder = Path::new(field(request, "folder")?);
    let name = field(request, "filename")?;
    win::check_name(name)?;
    let path = folder.join(name);
    ensure!(
        path.extension()
            .and_then(|s| s.to_str())
            .is_some_and(|x| extensions.iter().any(|e| x.eq_ignore_ascii_case(e))),
        "Choose the offered file type."
    );
    let _parents = local::parents(&path)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(&path)
        .context("Choose a new name in a writable folder; existing files are never replaced.")?;
    Ok(json!(path))
}

pub fn text_file(path: &Path, limit: usize) -> Result<String> {
    let bytes = read(path, limit)?;
    let text = if let Some(data) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let (words, tail) = data.as_chunks::<2>();
        ensure!(tail.is_empty(), "Unexpected end of UTF-16 text.");
        String::from_utf16(
            &words
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        )?
    } else {
        String::from_utf8(
            bytes
                .strip_prefix(&[0xef, 0xbb, 0xbf])
                .unwrap_or(&bytes)
                .to_vec(),
        )
        .context("Use UTF-8 or BOM-marked UTF-16 LE text.")?
    };
    ensure!(
        !text.contains('\0') && text.len() <= limit,
        "Use plain text up to {} KiB.",
        limit / 1024
    );
    Ok(text)
}

fn tray(request: &Value) -> Result<Value> {
    let inputs: Vec<PathBuf> = serde_json::from_value(request["paths"].clone())?;
    let limit = if request["tool"] == "integrity" {
        256
    } else {
        128
    };
    ensure!(
        (1..=limit).contains(&inputs.len()),
        "Choose 1–{limit} files or up to 8 folders."
    );
    let mut rows = vec![];
    let mut folders = 0;
    let mut seen = HashSet::new();
    for (i, path) in inputs.iter().enumerate() {
        ensure!(
            crate::store::local(path) && seen.insert(path.to_string_lossy().to_uppercase()),
            "Choose distinct local paths."
        );
        let _parents = local::parents(path)?;
        let metadata = path
            .symlink_metadata()
            .with_context(|| format!("Cannot access input {}", i + 1))?;
        let directory = metadata.is_dir();
        let valid = local::open(path, directory, false)?;
        let metadata = valid.metadata()?;
        if directory {
            ensure!(
                path.parent().is_some(),
                "Choose a narrower folder, not a whole drive."
            );
            folders += 1;
        }
        rows.push(json!({"path":path,"folder":directory,"bytes":metadata.len(),"name":path.file_name().unwrap_or_default().to_string_lossy()}));
    }
    ensure!(
        folders == 0 || folders == inputs.len() && folders <= 8,
        "Choose files together, or up to 8 folders separately."
    );
    let mut choices = if folders > 0 {
        vec!["finder", "locks", "peek"]
    } else {
        vec!["peek", "batch", "integrity", "locks"]
    };
    if folders == 0 {
        let image = inputs.iter().zip(&rows).all(|(p, row)| {
            images::supported(p)
                && row["bytes"]
                    .as_u64()
                    .is_some_and(|len| len <= images::FILE_LIMIT as u64)
        });
        let convertible = inputs.iter().zip(&rows).all(|(path, row)| {
            images::copies::supported(path, row["bytes"].as_u64().unwrap_or_default())
        });
        if convertible {
            choices.push("images");
        }
        if inputs.len() == 1 {
            let path = &inputs[0];
            let size = rows[0]["bytes"].as_u64().unwrap_or_default();
            let ext = path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            if image {
                choices.extend(["lens", "canvas", "spec"]);
                if ext != "webp" {
                    choices.push("scenes");
                }
            }
            if size <= 16 * 1024 * 1024 {
                choices.push("devtools");
            }
            if ext == "exe" && size > 0 {
                choices.push("orbit");
            }
            if size <= 512 * 1024
                && !image
                && !convertible
                && !matches!(
                    ext.as_str(),
                    "ico"
                        | "heif"
                        | "heic"
                        | "pdf"
                        | "zip"
                        | "7z"
                        | "rar"
                        | "exe"
                        | "dll"
                        | "msi"
                        | "docx"
                        | "xlsx"
                        | "pptx"
                        | "wav"
                        | "mp3"
                        | "mp4"
                        | "avi"
                        | "mkv"
                        | "webm"
                )
            {
                if ext == "reg" {
                    choices.push("registry");
                }
                choices.extend(["templates", "hosts", "profiles"]);
            }
        }
    }
    if let Some(tool) = request["tool"].as_str() {
        ensure!(
            choices.contains(&tool) || (tool == "tray" && folders == 0),
            "Choose a compatible type, size and number of local inputs for this tool."
        );
        match tool {
            "templates" | "hosts" | "registry" | "profiles" => {
                text_file(&inputs[0], 512 * 1024)?;
            }
            "images" => {
                for path in &inputs {
                    images::copies::check_file(path)?;
                }
            }
            "lens" | "canvas" | "spec" | "scenes" => {
                for path in &inputs {
                    images::validate(path)?;
                }
            }
            "batch" | "orbit" => {
                for path in &inputs {
                    win::check_path(path)?;
                }
            }
            _ => {}
        }
    }
    Ok(json!({"rows":rows,"tools":choices}))
}

pub fn peek(request: &Value) -> Result<Value> {
    requested(request)?;
    let path = paths(request, 1, false)?.remove(0);
    let _parents = local::parents(&path)?;
    let file = local::open(&path, false, true)?;
    let length = file.metadata()?.len();
    let mut hex = request["hex"] == true;
    let mut limit = if hex { 128 << 10 } else { 2 << 20 };
    let mut data = vec![];
    file.take(limit).read_to_end(&mut data)?;
    if request["mode"] == "Auto"
        && !data.starts_with(&[255, 254])
        && !data.starts_with(&[254, 255])
        && (data.contains(&0) || std::str::from_utf8(&data).is_err_and(|e| e.error_len().is_some()))
    {
        hex = true;
        limit = 128 << 10;
        data.truncate(limit as usize);
    }
    let value = if hex {
        let mut lines = Vec::new();
        for (n, chunk) in data.chunks(16).enumerate() {
            let bytes = chunk
                .iter()
                .map(|b| format!("{b:02X} "))
                .collect::<String>();
            let ascii = chunk
                .iter()
                .map(|b| {
                    if (32..=126).contains(b) {
                        *b as char
                    } else {
                        '.'
                    }
                })
                .collect::<String>();
            lines.push(format!("{:08X}   {bytes:48}  {ascii}", n * 16));
        }
        lines.join("\n")
    } else if data.starts_with(&[255, 254]) || data.starts_with(&[254, 255]) {
        String::from_utf16_lossy(
            &data[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(if data[0] == 255 {
                    u16::from_le_bytes
                } else {
                    u16::from_be_bytes
                })
                .collect::<Vec<_>>(),
        )
    } else {
        ensure!(
            !data.contains(&0),
            "Binary file. Choose Hex or Image instead."
        );
        String::from_utf8_lossy(&data)
            .trim_start_matches('\u{feff}')
            .to_owned()
    };
    Ok(
        json!({"bytes":length,"truncated":length>limit,"text":value,"info":format!("{}   ·   {length} bytes", if hex {"Hex"} else {"Text"})}),
    )
}

fn locks(request: &Value) -> Result<Value> {
    requested(request)?;
    let mut skipped = 0;
    let mut capped = false;
    let local = if request["folders"] == true {
        let mut files = vec![];
        let roots = paths(request, 8, true)?;
        ensure!(
            roots.iter().all(|p| p.parent().is_some()),
            "Choose a narrower folder, not a whole drive."
        );
        let mut scanner = scan::Scanner::new(roots.clone(), scan::Options::default());
        while scanner.progress.stage == scan::Stage::Scanning {
            if let Some(item) = scanner.step()
                && !item.directory
            {
                let path = roots[item.root].join(item.relative.as_ref());
                if check(&path, false).is_ok() {
                    files.push(path);
                } else {
                    skipped += 1;
                }
            }
            if files.len() >= 256 || scanner.progress.count() >= 2048 {
                capped = true;
                break;
            }
        }
        skipped += scanner.progress.skipped + scanner.progress.errors;
        files
    } else {
        paths(request, 128, false)?
    };
    ensure!(!local.is_empty(), "No eligible files in the selection.");
    let result = restart::query(&local)?;
    let items=result.iter().map(|info|{
        let item=restart::Process::new(info);
        json!({"name":item.name,"pid":info.Process.dwProcessId,"kind":item.kind,"image":item.image,"advice":item.advice})
    }).collect::<Vec<_>>();
    Ok(json!({"items":items,"checked":local.len(),"skipped":skipped,"capped":capped}))
}

enum DigestState {
    Small(Sha256),
    Large(Sha512),
}
struct Stream {
    file: File,
    stamp: win::Stamp,
    path: PathBuf,
    digest: DigestState,
    count: u64,
}

impl Stream {
    fn start(path: &Path, large: bool) -> Result<Self> {
        let _parents = local::parents(path)?;
        let file = local::open(path, false, true)?;
        Ok(Self {
            stamp: win::stamp(&file)?,
            file,
            path: path.to_owned(),
            count: 0,
            digest: if large {
                DigestState::Large(Sha512::new())
            } else {
                DigestState::Small(Sha256::new())
            },
        })
    }

    fn step(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let size = self.file.read(buffer)?;
        self.count += size as u64;
        ensure!(
            self.count <= self.stamp.size,
            "File changed during reading."
        );
        if size == 0 {
            ensure!(
                self.count == self.stamp.size && self.stamp == win::stamp(&self.file)?,
                "File changed during reading."
            );
        }
        match &mut self.digest {
            DigestState::Small(hash) => hash.update(&buffer[..size]),
            DigestState::Large(hash) => hash.update(&buffer[..size]),
        }
        Ok(size)
    }

    fn finish(self) -> String {
        match self.digest {
            DigestState::Small(hash) => format!("{:x}", hash.finalize()),
            DigestState::Large(hash) => format!("{:x}", hash.finalize()),
        }
    }
}

#[derive(Default)]
struct HashJob {
    queue: VecDeque<PathBuf>,
    active: Option<Stream>,
    large: bool,
    expected: String,
    processed: u64,
}

impl HashJob {
    fn start(request: &Value) -> Result<Self> {
        requested(request)?;
        let large = request["large"] == true;
        let expected = field(request, "expected")?
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        ensure!(
            expected.is_empty()
                || expected.len() == if large { 128 } else { 64 }
                    && expected.bytes().all(|b| b.is_ascii_hexdigit()),
            "Paste one complete hexadecimal digest for the chosen algorithm."
        );
        Ok(Self {
            queue: paths(request, 256, false)?.into(),
            large,
            expected,
            ..Self::default()
        })
    }

    fn advance(&mut self) -> Value {
        let deadline = Instant::now() + Duration::from_millis(65);
        let mut buffer = vec![0u8; 256 * 1024];
        let mut rows = vec![];
        while Instant::now() < deadline {
            if self.active.is_none() {
                let Some(path) = self.queue.pop_front() else {
                    break;
                };
                match Stream::start(&path, self.large) {
                    Ok(stream) => self.active = Some(stream),
                    Err(e) => {
                        rows.push(json!({"path":path,"error":e.to_string()}));
                        continue;
                    }
                }
            }
            let Some(mut stream) = self.active.take() else {
                break;
            };
            match stream.step(&mut buffer) {
                Ok(0) => {
                    let path = stream.path.clone();
                    let digest = stream.finish();
                    let status = if self.expected.is_empty() {
                        ""
                    } else if self.expected == digest {
                        "Match"
                    } else {
                        "Mismatch"
                    };
                    rows.push(json!({"path":path,"digest":digest,"status":status}));
                }
                Ok(size) => {
                    self.processed += size as u64;
                    self.active = Some(stream);
                }
                Err(error) => rows.push(json!({"path":stream.path,"error":error.to_string()})),
            }
        }
        json!({"rows":rows,"bytes":self.processed,"done":self.active.is_none() && self.queue.is_empty()})
    }
}

struct Finder {
    scanner: scan::Scanner,
    ranker: search::Ranker,
    roots: Vec<PathBuf>,
}

impl Finder {
    fn start(request: &Value) -> Result<Self> {
        requested(request)?;
        let roots = paths(request, 8, true)?;
        ensure!(
            roots.iter().all(|p| p.parent().is_some()),
            "Choose a narrower folder, not a whole drive."
        );
        let options = scan::Options {
            include_hidden: request["hidden"] == true,
            ignore_build: request["build"] != true,
            use_ignores: request["ignores"] == true,
        };
        let query = search::Query {
            text: field(request, "query")?.into(),
            include: field(request, "include")?.into(),
            exclude: field(request, "exclude")?.into(),
            case: request["case"] == true,
            kind: match request["kind"].as_str() {
                Some("Files") => search::Kind::Files,
                Some("Folders") => search::Kind::Folders,
                _ => search::Kind::All,
            },
        };
        ensure!(
            query.text.len() <= 512 && query.include.len().max(query.exclude.len()) <= 1024,
            "Use shorter search terms and globs."
        );
        Ok(Self {
            scanner: scan::Scanner::new(roots.clone(), options),
            ranker: search::Ranker::new(query).map_err(anyhow::Error::msg)?,
            roots,
        })
    }

    fn advance(&mut self, stop: bool) -> Value {
        if stop {
            self.scanner.finish(scan::Stage::Cancelled);
        }
        let deadline = Instant::now() + Duration::from_millis(80);
        while self.scanner.progress.stage == scan::Stage::Scanning && Instant::now() < deadline {
            if let Some(entry) = self.scanner.step() {
                self.ranker.add(&entry);
            }
        }
        let p = &self.scanner.progress;
        let done = p.stage != scan::Stage::Scanning;
        let items = if done {
            self.ranker
                .results()
                .into_iter()
                .map(|hit| {
                    let path = self.roots[hit.entry.root].join(hit.entry.relative.as_ref());
                    json!({"path":path,"folder":hit.entry.directory})
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        json!({"done":done,"stage":format!("{:?}",p.stage),"matches":self.ranker.matches,
            "count":p.count(),"skipped":p.skipped,"errors":p.errors,"items":items})
    }
}

fn steps(request: &Value) -> Result<Vec<Step>> {
    let values = request["rules"].as_array().context("Add a rule.")?;
    ensure!(
        (1..=plan::MAX_RULES).contains(&values.len()),
        "Add 1–32 rules."
    );
    values
        .iter()
        .map(|item| {
            let first = item["first"].as_str().unwrap_or_default();
            let second = item["second"].as_str().unwrap_or_default();
            ensure!(
                first.len().max(second.len()) <= 512,
                "Shorten the rule value."
            );
            let rule = match field(item, "kind")? {
                "Affix" => Rule::Affix {
                    prefix: first.into(),
                    suffix: second.into(),
                },
                "Replace" => Rule::Replace {
                    find: first.into(),
                    with: second.into(),
                },
                "Number" | "Sequence" => {
                    let digits = second.parse::<usize>().context("Set digits to 1–9.")?;
                    ensure!((1..=9).contains(&digits), "Set digits to 1–9.");
                    Rule::Number {
                        start: first.parse().context("Choose a starting number.")?,
                        digits,
                        append: item["kind"] == "Number",
                    }
                }
                "Uppercase" | "Lowercase" => Rule::Case {
                    upper: item["kind"] == "Uppercase",
                },
                "Extension" => Rule::Organize(Group::Extension),
                "Kind" => Rule::Organize(Group::Kind),
                "Month" => Rule::Organize(Group::Month),
                "Subfolder" => Rule::Organize(Group::Folder(first.into())),
                "Photo clock" => Rule::Clock(clock::Clock {
                    pair: true,
                    recorded: first.into(),
                    actual: second.into(),
                    ..Default::default()
                }),
                "Fit" | "Stretch" => Rule::Resize {
                    width: first.parse().context("Enter a pixel width.")?,
                    height: second.parse().context("Enter a pixel height.")?,
                    fit: item["kind"] == "Fit",
                },
                "Convert" => Rule::Convert(match first {
                    "PNG" => Format::Png,
                    "JPEG" => Format::Jpeg,
                    "WebP" => Format::WebP,
                    "BMP" => Format::Bmp,
                    _ => bail!("Choose the output format."),
                }),
                _ => bail!("Choose a supported rule."),
            };
            Ok(Step {
                enabled: item["enabled"] != false,
                rule,
            })
        })
        .collect()
}

struct Batch {
    rows: Vec<plan::Row>,
    steps: Vec<Step>,
}

#[derive(Default)]
pub struct Files {
    quick: quick_preview::Preview,
    job: Option<HashJob>,
    finder: Option<Finder>,
    pending: Option<Batch>,
    runs: Vec<history::Run>,
    ticket: u64,
    history_ticket: u64,
}

impl Files {
    fn preview(&mut self, request: &Value) -> Result<Value> {
        self.pending = None;
        let inputs = paths(request, 128, false)?;
        let steps = steps(request)?;
        let rows = plan::preview(&inputs, &steps);
        if request["copies"] == true {
            ensure!(
                rows.iter().all(|row| !row.changed() || row.is_copy()),
                "The image tool only creates new copies. Add a resize or conversion rule."
            );
        }
        self.ticket += 1;
        let valid =
            rows.iter().all(|row| row.issue.is_none()) && rows.iter().any(|row| row.changed());
        let items=rows.iter().map(|row|json!({"source":row.source,"target":row.target,"copy":row.is_copy(),"changed":row.changed(),
            "error":row.issue,"skip":row.skipped,"photo":row.clock.as_ref().map(|c|c.details()),
            "size":row.image.as_ref().map(|image|image.after())})).collect::<Vec<_>>();
        if valid {
            self.pending = Some(Batch { rows, steps });
        }
        Ok(json!({"rows":items,"valid":valid,"ticket":self.ticket}))
    }

    fn journal(&mut self) -> Result<Value> {
        self.runs = history::list(&crate::data_dir()?.join("Batches"))?;
        self.history_ticket += 1;
        let runs = self
            .runs
            .iter()
            .map(|run| {
                let records = run
                    .records
                    .iter()
                    .map(|(_, r)| json!({"original":r.source,"target":r.target,"copy":r.is_copy()}))
                    .collect::<Vec<_>>();
                json!({"label":run.label,"items":records})
            })
            .collect::<Vec<_>>();
        Ok(json!({"ticket":self.history_ticket,"runs":runs}))
    }

    fn commit(&mut self, op: &str, request: &Value) -> Result<Value> {
        confirmed(request)?;
        let report = if op == "file.apply" {
            let batch = self.pending.take().context("Preview the batch again.")?;
            ensure!(
                request["ticket"] == self.ticket,
                "The batch changed. Preview it again."
            );
            history::apply(
                &crate::data_dir()?.join("Batches"),
                &batch.rows,
                &batch.steps,
                |_, _, _| true,
            )?
        } else {
            ensure!(
                request["ticket"] == self.history_ticket,
                "Reload history before undoing."
            );
            let index: usize = serde_json::from_value(request["index"].clone())?;
            let run = self.runs.get(index).context("Select a run.")?;
            history::undo(run, op == "file.forget", |_, _, _| true)?
        };
        self.runs.clear();
        self.history_ticket += 1;
        Ok(json!({"done":report.done,"errors":report.errors}))
    }

    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op {
            "file.tray" => tray(request),
            "file.peek" => peek(request),
            "file.document" | "file.mediaOpened" => self.quick.read(request),
            "file.locks" => locks(request),
            "file.reveal" => {
                confirmed(request)?;
                let folders = request["folder"] == true;
                local::reveal(&paths(request, 1, folders)?[0], folders)?;
                Ok(json!(true))
            }
            "file.hash" | "file.hashNext" => {
                if op == "file.hash" {
                    ensure!(self.job.is_none(), "Finish or cancel the current batch.");
                    self.job = Some(HashJob::start(request)?);
                }
                let reply = self
                    .job
                    .as_mut()
                    .context("Start a checksum batch.")?
                    .advance();
                if reply["done"] == true {
                    self.job = None;
                }
                Ok(reply)
            }
            "file.hashStop" => {
                self.job = None;
                Ok(json!(true))
            }
            "file.find" | "file.findNext" | "file.findStop" => {
                if op == "file.find" {
                    ensure!(
                        self.finder.is_none(),
                        "Finish or cancel the current search."
                    );
                    self.finder = Some(Finder::start(request)?);
                }
                let reply = self
                    .finder
                    .as_mut()
                    .context("Start a folder search.")?
                    .advance(op == "file.findStop");
                if reply["done"] == true {
                    self.finder = None;
                }
                Ok(reply)
            }
            "file.preview" => self.preview(request),
            "file.history" => self.journal(),
            "file.apply" | "file.undo" | "file.forget" => self.commit(op, request),
            "file.write" => {
                let text = field(request, "text")?;
                ensure!(
                    !text.is_empty() && text.len() <= 8 * 1024 * 1024 && !text.contains('\0'),
                    "Choose non-empty plain text up to 8 MiB."
                );
                write_new(request, text.as_bytes(), &["txt", "md", "env", "tsv"])
            }
            _ => bail!("Unknown file action."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tray_limits_still_gif_and_tiff_to_compatible_image_tools() -> Result<()> {
        let dir = tempfile::tempdir()?;
        for name in ["still.gif", "photo.tiff"] {
            let path = dir.path().join(name);
            image::RgbaImage::new(3, 2).save(&path)?;
            let result = tray(&json!({"paths":[path],"tool":"images"}))?;
            let tools = result["tools"].as_array().unwrap();
            assert!(tools.iter().any(|t| t == "images"));
            for tool in ["canvas", "lens", "spec", "scenes", "templates"] {
                assert!(!tools.iter().any(|t| t == tool));
            }
            let disguised = dir.path().join("wrong.jpg");
            std::fs::rename(path, &disguised)?;
            assert!(tray(&json!({"paths":[disguised],"tool":"images"})).is_err());
            std::fs::remove_file(disguised)?;
        }
        Ok(())
    }

    #[test]
    fn invalid_batch_skips_processing_and_keeps_all_files_untouched() -> Result<()> {
        let path = std::env::current_dir()?.join("Cargo.toml");
        let invalid = json!({"paths":[&path,r"\\server\test"]});
        assert!(tray(&invalid).is_err());
        assert!(tray(&json!({"paths":[&path,&path]})).is_err());
        let mut files = Files::default();
        let reply = files
            .preview(&json!({"paths":[&path],"rules":[{"kind":"Affix","first":"prefix-"}]}))?;
        assert_eq!(reply["valid"], true);
        assert!(
            files
                .commit("file.apply", &json!({"ticket":reply["ticket"]}))
                .is_err()
        );
        assert!(
            files
                .commit("file.apply", &json!({"ticket":0,"confirmed":true}))
                .is_err()
        );
        assert!(path.is_file());
        Ok(())
    }
    #[test]
    fn hash_is_streamed_and_checked_without_partial_results() -> Result<()> {
        let path = std::env::current_dir()?.join("Cargo.toml");
        let digest = format!("{:x}", Sha256::digest(std::fs::read(&path)?));
        let input = json!({"paths":[path],"requested":true,"expected":digest});
        let mut job = HashJob::start(&input)?;
        let result = job.advance();
        assert_eq!(result["rows"][0]["status"], "Match");
        assert_eq!(result["done"], true);
        assert!(HashJob::start(&json!({"expected":"bad","requested":true})).is_err());
        assert!(locks(&json!({})).is_err());
        assert!(Finder::start(&json!({})).is_err());
        Ok(())
    }
}
