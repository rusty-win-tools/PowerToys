use crate::local;
use pulse_ui::{Latest, egui::Context};
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

const MAX_BYTES: usize = 32 * 1024;
const MAX_LINES: usize = 240;

#[derive(Debug, PartialEq, Eq)]
pub struct Sample {
    pub size: u64,
    pub text: Option<String>,
    pub clipped: bool,
}

fn decode(data: &[u8], clipped: bool) -> Option<String> {
    if data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[0xfe, 0xff]) {
        if !clipped && !data.len().is_multiple_of(2) {
            return None;
        }
        let mut words: Vec<_> = data[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| {
                if data[0] == 0xff {
                    u16::from_le_bytes(b)
                } else {
                    u16::from_be_bytes(b)
                }
            })
            .collect();
        if clipped && words.last().is_some_and(|v| (0xd800..=0xdbff).contains(v)) {
            words.pop();
        }
        return String::from_utf16(&words).ok();
    }
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    match std::str::from_utf8(data) {
        Ok(text) => Some(text.to_owned()),
        Err(e) if clipped && e.error_len().is_none() => {
            std::str::from_utf8(&data[..e.valid_up_to()])
                .ok()
                .map(str::to_owned)
        }
        Err(_) => None,
    }
}

fn read(path: &Path) -> io::Result<Sample> {
    let _guards = local::parents(path)?;
    let file = local::open(path, false, true)?;
    let size = file.metadata()?.len();
    let mut data = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut data)?;
    let mut clipped = data.len() > MAX_BYTES;
    data.truncate(MAX_BYTES);
    let mut text = decode(&data, clipped).filter(|s| {
        !s.chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    });
    if let Some(s) = &mut text {
        if let Some((end, _)) = s.match_indices('\n').nth(MAX_LINES - 1)
            && end + 1 < s.len()
        {
            s.truncate(end);
            clipped = true;
        }
        s.retain(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'));
    }
    Ok(Sample {
        size,
        text,
        clipped,
    })
}

pub enum Action {
    Preview(Option<PathBuf>),
    Reveal(PathBuf, bool),
}

pub struct Preview {
    pub path: PathBuf,
    pub result: io::Result<Sample>,
}

pub struct Files {
    pub actions: mpsc::Sender<Action>,
    pub preview: Arc<Latest<Preview>>,
    pub notices: Arc<Latest<String>>,
}

impl Files {
    pub fn spawn(ctx: &Context) -> io::Result<Self> {
        let (actions, input) = mpsc::channel();
        let preview = Latest::new(ctx);
        let notices = Latest::new(ctx);
        let out = preview.clone();
        let message = notices.clone();
        thread::Builder::new()
            .name("Local preview".into())
            .spawn(move || {
                let mut pending: Option<PathBuf> = None;
                loop {
                    let action = if let Some(path) = pending.take() {
                        match input.recv_timeout(Duration::from_millis(110)) {
                            Ok(next) => {
                                pending = Some(path);
                                next
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                out.post(Preview {
                                    result: read(&path),
                                    path,
                                });
                                continue;
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    } else {
                        let Ok(next) = input.recv() else { return };
                        next
                    };
                    match action {
                        Action::Preview(path) => pending = path,
                        Action::Reveal(path, folder) => {
                            if let Err(e) = local::reveal(&path, folder) {
                                message.post(format!("Could not reveal item: {e} Try a rescan."));
                            }
                        }
                    }
                }
            })?;
        Ok(Self {
            actions,
            preview,
            notices,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Fixture;
    use std::fs;

    #[test]
    fn bounded_preview_handles_split_utf8_utf16_binary_and_disappearance() {
        let dir = Fixture::new();
        let path = dir.path.join("sample");
        fs::write(&path, "a".repeat(MAX_BYTES - 1) + "𝄞").unwrap();
        let sample = read(&path).unwrap();
        assert!(sample.clipped);
        assert_eq!(sample.text.unwrap().len(), MAX_BYTES - 1);
        fs::write(&path, b"\xff\xfeh\0i\0").unwrap();
        assert_eq!(read(&path).unwrap().text.as_deref(), Some("hi"));
        fs::write(&path, b"MZ\x00\x01").unwrap();
        assert!(read(&path).unwrap().text.is_none());
        fs::write(&path, "line\n".repeat(MAX_LINES + 1)).unwrap();
        let sample = read(&path).unwrap();
        assert!(sample.clipped);
        assert_eq!(sample.text.unwrap().lines().count(), MAX_LINES);
        fs::remove_file(&path).unwrap();
        assert!(read(&path).is_err());
    }

    #[test]
    fn links_are_not_previewed_if_supported_by_this_host() {
        let dir = Fixture::new();
        let target = dir.path.join("target");
        let link = dir.path.join("alias");
        fs::write(&target, "not read through a link").unwrap();
        if std::os::windows::fs::symlink_file(target, &link).is_ok() {
            assert!(read(&link).is_err());
        }
    }
}
