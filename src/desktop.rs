#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Bounds {
    pub fn overlaps(self, other: Self) -> bool {
        self.x < other.x.saturating_add(other.w)
            && other.x < self.x.saturating_add(self.w)
            && self.y < other.y.saturating_add(other.h)
            && other.y < self.y.saturating_add(self.h)
    }

    pub fn size(self) -> String {
        format!("{} × {}", self.w, self.h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Display {
    pub handle: isize,
    pub work: Bounds,
    pub primary: bool,
}

// Edges, not widths, in sixths. Adjacent tiles share the same rounding on odd displays.
pub const TILES: &[(&str, [i32; 4])] = &[
    ("Left half", [0, 0, 3, 6]),
    ("Right half", [3, 0, 6, 6]),
    ("Top half", [0, 0, 6, 3]),
    ("Bottom half", [0, 3, 6, 6]),
    ("Left third", [0, 0, 2, 6]),
    ("Middle third", [2, 0, 4, 6]),
    ("Right third", [4, 0, 6, 6]),
    ("Left two thirds", [0, 0, 4, 6]),
    ("Right two thirds", [2, 0, 6, 6]),
    ("Top left", [0, 0, 3, 3]),
    ("Top right", [3, 0, 6, 3]),
    ("Bottom left", [0, 3, 3, 6]),
    ("Bottom right", [3, 3, 6, 6]),
    ("Center", [1, 1, 5, 5]),
    ("Fill work area", [0, 0, 6, 6]),
];

pub fn tile(work: Bounds, index: usize, inset: i32) -> Bounds {
    let [l, t, r, b] = TILES[index].1;
    let (x, y) = (l * work.w / 6, t * work.h / 6);
    let (w, h) = (r * work.w / 6 - x, b * work.h / 6 - y);
    let gap = inset.min((w.min(h) - 1) / 2).max(0);
    Bounds {
        x: work.x + x + gap,
        y: work.y + y + gap,
        w: w - gap * 2,
        h: h - gap * 2,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowId {
    pub handle: isize,
    pub process: u32,
    pub thread: u32,
    pub class: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Normal,
    Minimized,
    Maximized,
}

#[derive(Clone, Debug)]
pub struct Window {
    pub id: WindowId,
    pub title: String,
    pub bounds: Bounds,
    pub state: State,
    pub top: bool,
}

pub trait Desktop {
    fn identity(&self, handle: isize) -> Option<WindowId>;
    fn inspect(&self, id: WindowId) -> Option<Window>;
    fn displays(&self) -> Result<Vec<Display>, String>;
    fn set_top(&self, id: WindowId, enabled: bool) -> Result<(), String>;
    fn place(&self, id: WindowId, bounds: Bounds) -> Result<(), String>;
}

pub struct Session<D: Desktop> {
    desktop: D,
    pub pins: Vec<WindowId>,
    pub previous: Option<Window>,
}

impl<D: Desktop> Session<D> {
    pub fn new(desktop: D) -> Self {
        Self {
            desktop,
            pins: Vec::new(),
            previous: None,
        }
    }

    fn current(&self, id: WindowId) -> Result<Window, String> {
        self.desktop
            .inspect(id)
            .filter(|window| self.desktop.identity(id.handle) == Some(window.id) && window.id == id)
            .ok_or_else(|| "Window unavailable. Refresh and select another window.".to_string())
    }

    pub fn pin(&mut self, id: WindowId) -> Result<(), String> {
        if self.current(id)?.top || self.pins.contains(&id) {
            return Err("Already on top. Only pins made here can be released.".into());
        }
        self.desktop.set_top(id, true)?;
        self.pins.push(id);
        Ok(())
    }

    pub fn release(&mut self, id: WindowId) -> Result<(), String> {
        if self.pins.contains(&id) {
            // A handle can be recycled, and a pinned window can be hidden or minimized.
            if self.desktop.identity(id.handle) == Some(id) {
                self.desktop.set_top(id, false)?;
            }
            self.pins.retain(|pin| *pin != id);
        }
        Ok(())
    }

    pub fn release_all(&mut self) -> Result<(), String> {
        let mut result = Ok(());
        for pin in self.pins.clone() {
            if let Err(err) = self.release(pin) {
                result = Err(err);
            }
        }
        result
    }

    fn movable(&self, id: WindowId) -> Result<Window, String> {
        let window = self.current(id)?;
        if window.state != State::Normal {
            return Err("Restore this window, then refresh before placing it.".into());
        }
        Ok(window)
    }

    pub fn arrange(
        &mut self,
        id: WindowId,
        display: Display,
        index: usize,
        inset: i32,
    ) -> Result<(), String> {
        if !self.desktop.displays()?.contains(&display) {
            return Err("The display layout changed. Refresh and check your preview.".into());
        }
        let window = self.movable(id)?;
        let target = tile(display.work, index, inset);
        if window.bounds == target {
            return Err("Already at the previewed position.".into());
        }
        self.desktop.place(id, target)?;
        self.previous = Some(window);
        Ok(())
    }

    pub fn arrange_group(
        &self,
        display: Display,
        targets: &[(WindowId, Bounds)],
        undo: &mut Vec<Window>,
    ) -> Result<(), String> {
        if !self.desktop.displays()?.contains(&display) {
            return Err("Displays changed. Refresh and review the layout.".into());
        }
        let mut review = Vec::new();
        for &(id, target) in targets {
            if review.iter().any(|(w, _): &(Window, Bounds)| w.id == id) {
                return Err("Choose a different window for each zone.".into());
            }
            review.push((self.movable(id)?, target));
        }
        if review.is_empty() {
            return Err("Assign at least one window.".into());
        }
        let mut moved = Vec::new();
        for (w, target) in review {
            if w.bounds == target {
                continue;
            }
            if let Err(e) = self
                .movable(w.id)
                .and_then(|_| self.desktop.place(w.id, target))
            {
                if !moved.is_empty() {
                    *undo = moved;
                }
                return Err(format!(
                    "Placement stopped: {e} Undo layout restores previously moved windows."
                ));
            }
            moved.push(w);
        }
        if !moved.is_empty() {
            *undo = moved;
        }
        Ok(())
    }

    pub fn restore_group(&self, undo: &mut Vec<Window>) -> Result<(), String> {
        let displays = self.desktop.displays()?;
        let mut failed = Vec::new();
        undo.retain(|w| {
            if self.desktop.identity(w.id.handle) != Some(w.id) {
                return false;
            }
            if displays.iter().any(|d| d.work.overlaps(w.bounds))
                && self
                    .movable(w.id)
                    .and_then(|_| self.desktop.place(w.id, w.bounds))
                    .is_ok()
            {
                return false;
            }
            failed.push(w.title.clone());
            true
        });
        if failed.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "Restore these windows or reconnect their display, then retry: {}",
                failed.join(", ")
            ))
        }
    }

    pub fn undo(&mut self) -> Result<(), String> {
        if let Some(before) = &self.previous {
            if !self
                .desktop
                .displays()?
                .iter()
                .any(|d| d.work.overlaps(before.bounds))
            {
                return Err("Original display unavailable. Reconnect it before undoing.".into());
            }
            self.movable(before.id)?;
            self.desktop.place(before.id, before.bounds)?;
            self.previous = None;
        }
        Ok(())
    }
}

impl<D: Desktop> Drop for Session<D> {
    fn drop(&mut self) {
        let _ = self.release_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    const LEFT: Display = Display {
        handle: 2,
        work: Bounds {
            x: -1921,
            y: -41,
            w: 1921,
            h: 1041,
        },
        primary: false,
    };
    const ID: WindowId = WindowId {
        handle: 10,
        process: 5,
        thread: 7,
        class: 8,
    };

    #[test]
    fn adjacent_tiles_cover_negative_work_area_without_rounding_gaps() {
        let [a, b, c] = [4, 5, 6].map(|i| tile(LEFT.work, i, 0));
        assert_eq!(a.x, LEFT.work.x);
        assert_eq!(a.x + a.w, b.x);
        assert_eq!(b.x + b.w, c.x);
        assert_eq!(c.x + c.w, 0);
        for i in 0..TILES.len() {
            let r = tile(LEFT.work, i, 16);
            assert!(r.x >= -1905 && r.y >= -25);
            assert!(r.x + r.w <= -16 && r.y + r.h <= 984);
        }
    }

    #[derive(Default)]
    struct Desk {
        reused: Cell<bool>,
        already_top: Cell<bool>,
        denied: Cell<bool>,
        change: Cell<bool>,
        pins: RefCell<Vec<bool>>,
        moves: RefCell<Vec<Bounds>>,
    }

    impl Desktop for &Desk {
        fn identity(&self, _: isize) -> Option<WindowId> {
            Some(WindowId {
                process: if self.reused.get() { 99 } else { 5 },
                ..ID
            })
        }
        fn inspect(&self, id: WindowId) -> Option<Window> {
            Some(Window {
                id,
                title: "Test".into(),
                bounds: LEFT.work,
                top: self.already_top.get(),
                state: State::Normal,
            })
        }
        fn displays(&self) -> Result<Vec<Display>, String> {
            Ok(if self.change.get() {
                vec![]
            } else {
                vec![LEFT]
            })
        }
        fn set_top(&self, _: WindowId, enabled: bool) -> Result<(), String> {
            if self.denied.get() {
                return Err("denied".into());
            }
            self.pins.borrow_mut().push(enabled);
            Ok(())
        }
        fn place(&self, _: WindowId, bounds: Bounds) -> Result<(), String> {
            self.moves.borrow_mut().push(bounds);
            Ok(())
        }
    }

    #[test]
    fn normal_exit_releases_only_owned_pins_and_retries_errors() {
        let desk = Desk::default();
        let mut s = Session::new(&desk);
        desk.already_top.set(true);
        assert!(s.pin(ID).is_err());
        s.release_all().unwrap();
        assert!(desk.pins.borrow().is_empty());
        desk.already_top.set(false);
        s.pin(ID).unwrap();
        desk.denied.set(true);
        assert!(s.release_all().is_err());
        desk.denied.set(false);
        drop(s);
        assert_eq!(desk.pins.take(), [true, false]);
    }

    #[test]
    fn replacement_window_never_receives_cleanup_or_undo() {
        let desk = Desk::default();
        let mut s = Session::new(&desk);
        s.pin(ID).unwrap();
        s.arrange(ID, LEFT, 2, 8).unwrap();
        desk.reused.set(true);
        assert!(s.undo().is_err());
        drop(s);
        assert_eq!(desk.pins.take(), [true]);
        assert_eq!(desk.moves.take(), [tile(LEFT.work, 2, 8)]);
    }

    #[test]
    fn failed_move_preserves_undo_and_disconnected_display_blocks_placement() {
        let desk = Desk::default();
        let mut s = Session::new(&desk);
        s.arrange(ID, LEFT, 3, 0).unwrap();
        desk.change.set(true);
        assert!(s.arrange(ID, LEFT, 0, 0).is_err());
        assert!(s.undo().is_err());
        desk.change.set(false);
        s.undo().unwrap();
        s.undo().unwrap();
        assert_eq!(desk.moves.take(), [tile(LEFT.work, 3, 0), LEFT.work]);
    }

    #[test]
    fn groups_validate_before_moving_and_restore_after_reconnecting() {
        let desk = Desk::default();
        let session = Session::new(&desk);
        let target = (ID, tile(LEFT.work, 1, 0));
        let mut undo = Vec::new();
        assert!(
            session
                .arrange_group(LEFT, &[target, target], &mut undo)
                .is_err()
        );
        assert!(desk.moves.borrow().is_empty());
        session.arrange_group(LEFT, &[target], &mut undo).unwrap();
        desk.change.set(true);
        assert!(session.restore_group(&mut undo).is_err());
        desk.change.set(false);
        session.restore_group(&mut undo).unwrap();
        assert_eq!(desk.moves.take(), [target.1, LEFT.work]);
        assert!(undo.is_empty());
    }
}
