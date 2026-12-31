#[path = r"..\..\..\src\desktop.rs"]
pub mod desktop;
#[path = r"..\..\..\src\native.rs"]
pub mod native;

pub mod bench;
pub mod mixer;

pub mod orbit;

// Embed only the headless workspace modules; no legacy window or shell is launched.
#[path = r"..\..\..\workspaces\scenes\src\apply.rs"]
pub mod apply;
pub use rusty_vision::{extract, ocr, region, source};
#[path = r"..\..\..\workspaces\recall\src\clipboard.rs"]
pub mod clipboard;
#[path = r"..\..\..\workspaces\batch\src\clock.rs"]
pub mod clock;
#[path = r"..\..\..\workspaces\dock\src\desk.rs"]
pub mod desk;
#[path = r"..\..\..\workspaces\batch\src\exif.rs"]
pub mod exif;
#[path = r"..\..\..\workspaces\batch\src\history.rs"]
pub mod history;
#[path = r"..\..\..\workspaces\fuzzyfinder\src\local.rs"]
pub mod local;
#[path = r"..\..\..\workspaces\batch\src\plan.rs"]
pub mod plan;
#[path = r"..\..\..\workspaces\awake\src\platform.rs"]
pub mod platform;
#[path = r"..\..\..\workspaces\lock\src\restart.rs"]
pub mod restart;
#[path = r"..\..\..\workspaces\fuzzyfinder\src\scan.rs"]
pub mod scan;
#[path = r"..\..\..\workspaces\scenes\src\scene.rs"]
pub mod scene;
#[path = r"..\..\..\workspaces\fuzzyfinder\src\search.rs"]
pub mod search;
#[path = r"..\..\..\workspaces\awake\src"]
mod awake {
    pub mod session;
}
pub use awake::session;
#[path = r"..\..\..\workspaces\devtools\src\tools\mod.rs"]
pub mod tools;
#[path = r"..\..\..\workspaces\scenes\src\native.rs"]
pub mod wallpaper;
#[path = r"..\..\..\workspaces\batch\src\win.rs"]
pub mod win;

pub mod smart {
    use crate::support as pulse_ui;
    include!(r"..\..\..\workspaces\recall\src\smart.rs");
}
pub mod pictures {
    use crate::support as pulse_ui;
    include!(r"..\..\..\workspaces\scenes\src\pictures.rs");
}
pub mod restore {
    use crate::support as pulse_ui;
    include!(r"..\..\..\workspaces\dock\src\restore.rs");
}
pub mod dock {
    use crate::support as pulse_ui;
    include!(r"..\..\..\workspaces\dock\src\native.rs");
}
pub mod gesture {
    use crate::support as pulse_ui;
    include!(r"..\..\..\workspaces\gesture\src\gesture.rs");
}
#[path = r"..\..\..\workspaces\gesture\src\capture.rs"]
pub mod capture;
pub mod listener {
    use crate::pointer_bridge as pulse_ui;
    include!(r"..\..\..\workspaces\gesture\src\listener.rs");
}
pub mod looks {
    use crate::support as pulse_ui;
    include!(r"..\..\..\workspaces\mousefunny\src\looks.rs");
}
mod pointer_bridge;
pub mod trail {
    use crate::pointer_bridge as pulse_ui;
    include!(r"..\..\..\workspaces\mousefunny\src\trail.rs");
}
pub mod overlay {
    use crate::pointer_bridge as pulse_ui;

    pub fn preview(brush: Brush, points: &[[f32; 2]], now: f64) -> Vec<serde_json::Value> {
        use crate::pointer_bridge::egui::Painter;
        let mut trail = Trail::default();
        for (i, [x, y]) in points.iter().copied().enumerate() {
            trail.step(brush, i as f64 / 60., Some(pos2(x, y)));
        }
        trail.step(brush, now, None);
        let painter = Painter::default();
        trail.draw(brush, now, Vec2::ZERO, |mark| mark.paint(&painter));
        painter.finish()
    }
    include!(r"..\..\..\workspaces\mousefunny\src\overlay.rs");
}

#[path = r"..\..\..\workspaces\recall\src\compose.rs"]
pub mod compose;
impl compose::Compose {
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
#[path = "paste_library.rs"]
pub mod library;
pub use library::{Command, Content};

pub mod archive {
    use crate::support as pulse_ui;
    include!(r"..\..\..\workspaces\peek\src\archive.rs");
}

pub mod formats {
    pub enum Content {
        Text(Vec<String>),
        Table(Table),
    }
    pub struct Table {
        pub columns: Vec<String>,
        pub rows: Vec<Vec<String>>,
        pub paths: Vec<std::path::PathBuf>,
    }
    pub fn lines(text: &str) -> (Vec<String>, bool) {
        let mut iter = text.lines();
        let rows = iter.by_ref().take(50_000).map(str::to_owned).collect();
        (rows, iter.next().is_some())
    }
}

pub mod support {
    pub fn bytes(size: u64) -> String {
        format!("{size} B")
    }

    pub fn save(path: &std::path::Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
        use std::io::Write;
        let dir = path
            .parent()
            .ok_or_else(|| std::io::Error::other("Missing profile folder."))?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(bytes.as_ref())?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }

    pub mod native {
        pub fn executable(pid: u32) -> Option<std::path::PathBuf> {
            use std::os::windows::io::{FromRawHandle, OwnedHandle};
            use windows_sys::Win32::System::Threading::*;
            let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if handle.is_null() {
                return None;
            }
            let _resource = unsafe { OwnedHandle::from_raw_handle(handle) };
            let mut buf = vec![0; 32768];
            let mut size = buf.len() as u32;
            let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
            (ok != 0).then(|| String::from_utf16_lossy(&buf[..size as usize]).into())
        }
    }
}
