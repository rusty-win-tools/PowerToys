//! Adapt the embedded workspaces' notification and drawing interfaces to the WinUI pipe.
pub use crate::support::{native, save};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

pub struct Latest<T> {
    message: Mutex<Option<T>>,
    generation: egui::Context,
}

impl<T> Latest<T> {
    pub fn new(queue: &egui::Context) -> Arc<Self> {
        Arc::new(Self {
            message: Mutex::default(),
            generation: queue.clone(),
        })
    }
    pub fn post(&self, message: T) {
        if let Ok(mut last) = self.message.lock() {
            *last = Some(message);
            self.generation.fetch_add(1, Ordering::Release);
        }
    }
    pub fn take(&self) -> Option<T> {
        self.message.lock().ok()?.take()
    }
}

// This is the workspace's import path, not a dependency on an immediate-mode UI.
pub mod egui {
    pub use ecolor::Color32;
    pub use emath::{Pos2, Vec2, pos2, vec2};
    use serde_json::{Value, json};
    use std::cell::RefCell;

    pub type Context = std::sync::Arc<super::AtomicU64>;
    pub struct ColorImage(pub image::RgbaImage);
    impl ColorImage {
        pub fn from_rgba_unmultiplied([w, h]: [usize; 2], pixels: &[u8]) -> Self {
            Self(
                image::RgbaImage::from_raw(w as u32, h as u32, pixels.to_vec())
                    .expect("Input is a decoded RGBA bitmap"),
            )
        }
    }
    pub struct Stroke(f32, Color32);
    impl Stroke {
        pub fn new(width: f32, color: Color32) -> Self {
            Self(width, color)
        }
    }

    #[derive(Default)]
    pub struct Painter(RefCell<Vec<Value>>);
    impl Painter {
        pub fn circle_filled(&self, p: Pos2, radius: f32, color: Color32) {
            self.circle_stroke(p, radius, Stroke::new(0., color));
        }
        pub fn circle_stroke(&self, p: Pos2, radius: f32, Stroke(width, color): Stroke) {
            self.0.borrow_mut().push(json!({
                "at":[p.x,p.y],"radius":radius,"width":width,"color":color.to_srgba_unmultiplied()
            }));
        }
        pub fn line_segment(&self, [a, b]: [Pos2; 2], Stroke(width, color): Stroke) {
            self.0.borrow_mut().push(json!({
                "at":[a.x,a.y],"end":[b.x,b.y],"width":width,"color":color.to_srgba_unmultiplied()
            }));
        }
        pub fn finish(self) -> Vec<Value> {
            self.0.into_inner()
        }
    }
}
