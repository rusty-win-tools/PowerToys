//! One-shot adapters for the toolbox's embedded Orbit workspace.
pub type Assignments = std::collections::BTreeMap<String, String>;
pub use desktop::Window;

#[allow(
    dead_code,
    reason = "Only one-shot inventory is used, not Orbit's UI catalog or thumbnails."
)]
mod desktop {
    mod pulse_ui {
        pub use crate::pointer_bridge::Latest;
        pub mod egui {
            pub use crate::pointer_bridge::egui::Context;
            pub use emath::{Rect, pos2};
        }
        pub mod native {
            pub use crate::support::native::executable;
            pub fn activate(handle: isize) -> bool {
                use windows_sys::Win32::UI::WindowsAndMessaging::*;
                unsafe {
                    if IsIconic(handle as _) != 0 {
                        ShowWindowAsync(handle as _, SW_RESTORE);
                    }
                    SetForegroundWindow(handle as _) != 0
                }
            }
        }
    }
    include!(r"..\..\..\workspaces\orbit\src\desktop.rs");
}

pub mod project {
    include!(concat!(env!("OUT_DIR"), r"\project.rs"));
}

pub mod favorites {
    use crate::support as pulse_ui;

    // Reviewing a handoff cannot create a trusted favorite or launch approval.
    pub fn check_input(path: &Path) -> Result<(), String> {
        let mut file = restore::local_file(path)?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        if !(1..=512 * 1024 * 1024).contains(&size) {
            return Err("Choose a desktop application up to 512 MiB.".into());
        }
        windows::fingerprint(&mut file).map(|_| ())
    }

    include!(concat!(env!("OUT_DIR"), r"\favorites.rs"));
}

pub mod restore {
    use crate::support as pulse_ui;

    pub fn capture_here(desktop: &impl Desktop) -> Result<Capture, String> {
        let displays = desktop.displays()?;
        let mut result = Capture {
            slots: vec![],
            skipped: vec![],
        };
        for window in desktop.windows()?.into_iter().filter(|w| w.here) {
            let name = window.app.clone();
            match capture_window(window, &displays) {
                Ok(slot) => result.slots.push(slot),
                Err(error) => result.skipped.push(format!("{name}: {error}")),
            }
        }
        Ok(result)
    }

    include!(concat!(env!("OUT_DIR"), r"\restore.rs"));
}
