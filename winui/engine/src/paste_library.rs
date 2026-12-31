use crate::pointer_bridge as pulse_ui;
use anyhow::Context as _;
use std::fs::File;

// Use the embedded encrypted collection, without its automatic startup watcher or UI loop.
pub struct Collection {
    db: Library,
    _lock: File,
    unreadable: usize,
    listener: Option<(Receiver<Command>, isize)>,
}

impl Collection {
    pub fn open(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&dir)?;
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("history.lock"))?;
        lock.try_lock()
            .context("Close the other toolbox's history first.")?;
        let days = match fs::read(dir.join("retention")) {
            Ok(bytes) => bytes
                .get(1)
                .copied()
                .filter(|n| matches!(n, 1 | 7 | 30))
                .context("Invalid history retention.")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 7,
            Err(e) => return Err(e.into()),
        };
        let mut db = Library {
            dir,
            items: Vec::new(),
            watch: None,
            days,
        };
        let unreadable = db.load()?;
        Ok(Self {
            db,
            _lock: lock,
            unreadable,
            listener: None,
        })
    }

    pub fn entries(&self) -> &[Arc<Entry>] {
        &self.db.items
    }
    pub fn unreadable(&self) -> usize {
        self.unreadable
    }
    pub fn days(&self) -> u8 {
        self.db.days
    }
    pub fn watching(&self) -> bool {
        self.db.watch.is_some()
    }
    pub fn cutoff(&self) -> i64 {
        cutoff(self.db.days)
    }

    pub fn find(&self, id: u64) -> Result<&Arc<Entry>> {
        self.db
            .items
            .iter()
            .find(|item| item.id == id && item.available(self.cutoff()))
            .context("That copy expired or was removed. Refresh the library.")
    }
    pub fn start(&mut self, owner: isize) -> Result<()> {
        ensure!(
            owner != 0 && !self.watching(),
            "Choose a valid window and stop any active listener first."
        );
        let (tx, rx) = mpsc::sync_channel(1);
        self.db.watch = Some(clipboard::Watch::start(tx, owner)?);
        self.listener = Some((rx, owner));
        Ok(())
    }
    pub fn stop(&mut self) {
        self.db.watch = None;
        self.listener = None;
    }
    pub fn poll(&mut self) -> Result<bool> {
        let Some((rx, owner)) = &self.listener else {
            return Ok(false);
        };
        if let Ok(Command::Capture) = rx.try_recv()
            && let Some(sequence) = self.db.watch.as_ref().and_then(clipboard::Watch::take)
            && let Some(copy) = clipboard::capture(sequence, *owner)?
        {
            self.db.capture(copy)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub fn save_draft(&mut self, id: Option<u64>, title: &str, body: Option<String>) -> Result<()> {
        ensure!(
            !title.is_empty() && title.len() <= 512 && !title.chars().any(char::is_control),
            "Give this copy a short name."
        );
        let mut entry = if let Some(id) = id {
            self.find(id)?;
            self.db.edit(id)?
        } else {
            Entry {
                id: self.db.new_id(),
                at: Utc::now().timestamp(),
                pinned: false,
                title: String::new(),
                content: Content::Snippet(String::new()),
                search: String::new(),
                subtitle: String::new(),
                size: 0,
                characters: 0,
            }
        };
        if let Some(body) = body {
            ensure!(
                matches!(entry.content, Content::Snippet(_))
                    && !body.trim().is_empty()
                    && body.len() <= TEXT_LIMIT
                    && !body.contains('\0'),
                "Use 1 byte to 1 MiB of non-empty snippet text."
            );
            entry.content = Content::Snippet(body);
        } else {
            ensure!(id.is_some(), "Enter snippet text.");
        }
        entry.title = title.to_owned();
        self.db.put(entry)
    }
    pub fn pin(&mut self, id: u64) -> Result<()> {
        self.find(id)?;
        let mut entry = self.db.edit(id)?;
        entry.pinned = !entry.pinned;
        self.db.put(entry)
    }
    pub fn remove(&mut self, id: u64) -> Result<()> {
        self.find(id)?;
        self.db.remove(id)
    }
    pub fn set_days(&mut self, days: u8) -> Result<()> {
        ensure!(matches!(days, 1 | 7 | 30), "Choose 1, 7 or 30 days.");
        save(&self.db.dir.join("retention"), [0, days])?;
        self.db.days = days;
        self.db.prune(false)
    }
    pub fn prune(&mut self, clear: bool) -> Result<()> {
        self.db.prune(clear)
    }
}

include!(r"..\..\..\workspaces\recall\src\library.rs");
