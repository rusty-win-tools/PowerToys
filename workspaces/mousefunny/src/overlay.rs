use crate::{
    looks::Brush,
    trail::{Mark, Trail},
};
use pulse_ui::egui::{Vec2, pos2};
use std::{
    io,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, PixmapMut, Stroke, Transform};
use windows_sys::{
    Win32::{
        Foundation::{HINSTANCE, HWND, POINT, SIZE},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    w,
};

pub const DURATIONS: [u64; 4] = [15, 30, 60, 120];
pub const SHORTCUT: &str = "Ctrl+Alt+Shift+F9";
const CLASS: *const u16 = w!("RustyMouseFunny.TimedTrail");
const SIDE: i32 = 576;
const BYTE_COUNT: usize = (SIDE * SIDE * 4) as usize;

#[derive(Clone, Copy)]
struct Clock {
    start: Instant,
    limit: Duration,
}

impl Clock {
    fn new(start: Instant, seconds: u64) -> Result<Self, String> {
        if !DURATIONS.contains(&seconds) {
            return Err("Choose a duration from 15 seconds to 2 minutes.".into());
        }
        Ok(Self {
            start,
            limit: Duration::from_secs(seconds),
        })
    }

    fn remaining(self, now: Instant) -> Duration {
        self.limit
            .saturating_sub(now.saturating_duration_since(self.start))
    }
}

#[derive(Default)]
struct Signal {
    stop: AtomicBool,
    ready: AtomicBool,
}

pub struct Session {
    pub brush: Brush,
    clock: Clock,
    signal: Arc<Signal>,
    worker: Option<JoinHandle<Result<&'static str, String>>>,
}

impl Session {
    pub fn start(brush: Brush, seconds: u64) -> Result<Self, String> {
        let clock = Clock::new(Instant::now(), seconds)?;
        let signal = Arc::new(Signal::default());
        let worker_signal = signal.clone();
        let worker = thread::Builder::new()
            .name("Timed desktop effect".into())
            .spawn(move || run(brush, clock, &worker_signal))
            .map_err(|e| format!("Couldn't start an overlay thread: {e}"))?;
        Ok(Self {
            brush,
            clock,
            signal,
            worker: Some(worker),
        })
    }

    pub fn stop(&self) {
        self.signal.stop.store(true, Ordering::Release);
    }

    pub fn status(&self) -> &'static str {
        if self.signal.stop.load(Ordering::Acquire) {
            "Stopping"
        } else if self.signal.ready.load(Ordering::Acquire) {
            "Desktop on"
        } else {
            "Starting"
        }
    }

    pub fn remaining(&self) -> (u64, f32) {
        let left = self.clock.remaining(Instant::now()).as_secs_f32();
        (left.ceil() as u64, left / self.clock.limit.as_secs_f32())
    }

    pub fn finished(&mut self) -> Option<Result<&'static str, String>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(
            self.worker
                .take()?
                .join()
                .unwrap_or_else(|_| Err("Overlay worker stopped unexpectedly.".into())),
        )
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run(brush: Brush, clock: Clock, signal: &Signal) -> Result<&'static str, String> {
    // Keep both the shortcut and timeout independent of the eframe window's repaint rate.
    let _shortcut = Shortcut::register()?;
    let mut layer = Layer::new()?;
    let mut trail = Trail::default();
    signal.ready.store(true, Ordering::Release);
    loop {
        let now = Instant::now();
        if signal.stop.load(Ordering::Acquire) {
            return Ok("Desktop effect stopped.");
        }
        if clock.remaining(now).is_zero() {
            return Ok("Timer ended. Desktop effect off.");
        }
        if poll_stop() {
            return Ok("Stop shortcut received. Desktop effect off.");
        }
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return Err("Pointer unavailable. Desktop effect stopped.".into());
        }
        let time = now.duration_since(clock.start).as_secs_f64();
        trail.step(brush, time, Some(pos2(point.x as f32, point.y as f32)));
        if trail.active() {
            layer.present(&trail, brush, time, point)?;
        } else {
            layer.hide();
        }
        let period = Duration::from_millis(if trail.active() { 16 } else { 24 });
        thread::sleep(period.saturating_sub(now.elapsed()));
    }
}

struct Shortcut;

impl Shortcut {
    fn register() -> Result<Self, String> {
        let modifiers = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
        if unsafe { RegisterHotKey(null_mut(), 1, modifiers, u32::from(VK_F9)) } == 0 {
            return Err(format!(
                "{SHORTCUT} is unavailable. Free the shortcut and try again. No overlay started."
            ));
        }
        Ok(Self)
    }
}

impl Drop for Shortcut {
    fn drop(&mut self) {
        unsafe { UnregisterHotKey(null_mut(), 1) };
    }
}

fn poll_stop() -> bool {
    let mut msg = MSG::default();
    // Bound the pump so a busy message queue cannot starve the deadline check.
    for _ in 0..32 {
        if unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } == 0 {
            break;
        }
        if msg.message == WM_QUIT || (msg.message == WM_HOTKEY && msg.wParam == 1) {
            return true;
        }
        unsafe { DispatchMessageW(&msg) };
    }
    false
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_CLOSE => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn failure(action: &str) -> String {
    format!(
        "Desktop effect off. {action}: {}",
        io::Error::last_os_error()
    )
}

struct Layer {
    instance: HINSTANCE,
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bytes: *mut u8,
    visible: bool,
}

impl Layer {
    fn new() -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                hInstance: instance,
                lpszClassName: CLASS,
                lpfnWndProc: Some(window_proc),
                ..Default::default()
            };
            if instance.is_null() || RegisterClassW(&class) == 0 {
                return Err(failure("Cannot register the overlay window"));
            }
            let mut layer = Self {
                instance,
                hwnd: null_mut(),
                dc: null_mut(),
                bitmap: null_mut(),
                old: null_mut(),
                bytes: null_mut(),
                visible: false,
            };
            layer.hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST,
                CLASS,
                w!("Rusty Mouse Funny effect"),
                WS_POPUP,
                0,
                0,
                SIDE,
                SIDE,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if layer.hwnd.is_null() {
                return Err(failure("Cannot create the click-through layer"));
            }
            layer.dc = CreateCompatibleDC(null_mut());
            if layer.dc.is_null() {
                return Err(failure("Cannot allocate the drawing context"));
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: SIDE,
                    biHeight: -SIDE,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            layer.bitmap =
                CreateDIBSection(layer.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if layer.bitmap.is_null() || bits.is_null() {
                return Err(failure("Cannot allocate the drawing tile"));
            }
            layer.bytes = bits.cast();
            layer.old = SelectObject(layer.dc, layer.bitmap);
            if layer.old.is_null() {
                return Err(failure("Cannot attach the drawing tile"));
            }
            Ok(layer)
        }
    }

    fn present(
        &mut self,
        trail: &Trail,
        brush: Brush,
        now: f64,
        point: POINT,
    ) -> Result<(), String> {
        let dst = POINT {
            x: point.x.saturating_sub(SIDE / 2),
            y: point.y.saturating_sub(SIDE / 2),
        };
        let offset = -Vec2::new(dst.x as f32, dst.y as f32);
        // A top-down 32-bpp DIB has SIDE * 4 bytes per row. Only this thread owns it.
        let frame = unsafe {
            self.bytes.write_bytes(0, BYTE_COUNT);
            std::slice::from_raw_parts_mut(self.bytes, BYTE_COUNT)
        };
        let mut pixels = PixmapMut::from_bytes(frame, SIDE as u32, SIDE as u32)
            .ok_or("Invalid overlay tile size.")?;
        trail.draw(brush, now, offset, |mark| raster(&mut pixels, mark));
        let size = SIZE { cx: SIDE, cy: SIDE };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            if UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &dst,
                &size,
                self.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) == 0
            {
                return Err(failure("Cannot display the transparent layer"));
            }
            if !self.visible {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.visible = true;
            }
        }
        Ok(())
    }

    fn hide(&mut self) {
        if self.visible {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            self.visible = false;
        }
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            UnregisterClassW(CLASS, self.instance);
        }
    }
}

fn raster(pixels: &mut PixmapMut<'_>, mark: Mark) {
    let (path, stroke, color) = match mark {
        Mark::Dot(c, r, color) => (PathBuilder::from_circle(c.x, c.y, r), None, color),
        Mark::Ring(c, r, width, color) => {
            (PathBuilder::from_circle(c.x, c.y, r), Some(width), color)
        }
        Mark::Line(a, b, width, color) => {
            let mut line = PathBuilder::new();
            line.move_to(a.x, a.y);
            line.line_to(b.x, b.y);
            (line.finish(), Some(width), color)
        }
    };
    let Some(path) = path else { return };
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let mut paint = Paint::default();
    // Tiny-skia premultiplies alpha; swapping red and blue produces Windows BGRA directly.
    paint.set_color_rgba8(b, g, r, a);
    if let Some(width) = stroke {
        let style = Stroke {
            width,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        pixels.stroke_path(&path, &paint, &style, Transform::identity(), None);
    } else {
        pixels.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looks::GALLERY;
    use pulse_ui::egui::Color32;

    #[test]
    fn session_deadline_is_fixed_and_never_wraps_after_sleep() {
        let start = Instant::now();
        assert!(Clock::new(start, 0).is_err());
        assert!(Clock::new(start, 3600).is_err());
        let clock = Clock::new(start, 15).unwrap();
        assert_eq!(
            clock.remaining(start + Duration::from_secs(14)),
            Duration::from_secs(1)
        );
        assert!(clock.remaining(start + Duration::from_secs(100)).is_zero());
    }

    #[test]
    fn translucent_red_is_premultiplied_bgra_without_a_background() {
        let mut data = [0u8; 16 * 16 * 4];
        let mut pix = PixmapMut::from_bytes(&mut data, 16, 16).unwrap();
        raster(
            &mut pix,
            Mark::Dot(
                pos2(8., 8.),
                4.,
                Color32::from_rgba_unmultiplied(255, 0, 0, 128),
            ),
        );
        let center = (8 * 16 + 8) * 4;
        assert_eq!(&data[center..center + 4], &[0, 0, 128, 128]);
        assert_eq!(&data[0..4], &[0; 4]);
    }

    #[test]
    fn every_preset_renders_into_a_synthetic_transparent_tile() {
        for (_, look) in GALLERY {
            let brush = Brush {
                look,
                reduced: false,
            };
            let mut trail = Trail::default();
            trail.step(brush, 0., Some(pos2(-1024., -500.)));
            trail.step(brush, 0.08, Some(pos2(-966., -500.)));
            let mut data = vec![0; 128 * 128 * 4];
            let mut pixels = PixmapMut::from_bytes(&mut data, 128, 128).unwrap();
            trail.draw(brush, 0.1, Vec2::new(1056., 564.), |mark| {
                raster(&mut pixels, mark)
            });
            let colored = data.as_chunks::<4>().0.iter().filter(|p| p[3] != 0).count();
            assert!((12..8192).contains(&colored), "{}", look.effect.name());
        }
    }
}
