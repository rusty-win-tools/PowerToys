//! Headless image workspaces. Lens uses a different Windows Runtime binding than the desktop tools.
extern crate self as pulse_ui;

mod conversion;
#[path = r"..\..\..\..\workspaces\canvas\src\document.rs"]
pub mod document;
#[path = r"..\..\..\..\workspaces\imageconverter\src"]
mod converter {
    pub mod media;
}
pub use converter::media;
#[path = r"..\..\..\..\workspaces\canvas\src\pixels.rs"]
pub mod pixels;
pub use conversion::{Export, Plan, Progress};
use conversion::{input_size, publish};

#[cfg(test)]
fn workspace() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

pub fn bytes(size: u64) -> String {
    format!("{:.1} KiB", size as f64 / 1024.)
}

// The shared raster code only needs geometry and an unpremultiplied pixel buffer.
pub mod egui {
    pub use emath::{Pos2, Rect, pos2, vec2};

    pub struct ColorImage {
        pub size: [usize; 2],
        pub pixels: Vec<Sample>,
    }

    pub struct Sample(pub [u8; 4]);

    impl ColorImage {
        pub fn from_rgba_unmultiplied(size: [usize; 2], data: &[u8]) -> Self {
            Self {
                size,
                pixels: data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(Sample)
                    .collect(),
            }
        }
    }

    #[cfg(test)]
    impl std::ops::Index<(usize, usize)> for ColorImage {
        type Output = Sample;

        fn index(&self, (x, y): (usize, usize)) -> &Sample {
            &self.pixels[y * self.size[0] + x]
        }
    }

    #[cfg(test)]
    impl Sample {
        pub fn r(&self) -> u8 {
            self.0[0]
        }
    }
}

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
