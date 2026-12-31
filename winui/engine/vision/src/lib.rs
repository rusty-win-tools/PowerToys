//! Lens uses a different Windows Runtime binding than the desktop tools.
extern crate self as pulse_ui;

#[path = r"..\..\..\..\workspaces\lens\src\extract.rs"]
pub mod extract;
#[path = r"..\..\..\..\workspaces\lens\src\ocr.rs"]
pub mod ocr;
#[path = r"..\..\..\..\workspaces\lens\src\capture.rs"]
pub mod region;

pub mod native {
    pub fn activate(handle: isize) {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(handle as _);
        }
    }
}

pub mod source {
    pub fn check_size(width: u32, height: u32) -> anyhow::Result<()> {
        anyhow::ensure!(
            (1..=16384).contains(&width)
                && (1..=16384).contains(&height)
                && u64::from(width) * u64::from(height) <= 24_000_000,
            "Choose an image up to 24 megapixels and 16,384 pixels per edge."
        );
        Ok(())
    }
}
