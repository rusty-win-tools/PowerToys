use pulse_ui::{self as p, egui::*};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Media::MediaFoundation::*,
        System::Com::*,
        UI::WindowsAndMessaging::*,
    },
    core::{BSTR, Interface, implement, w},
};

#[implement(IMFMediaEngineNotify)]
struct Events {
    ctx: Context,
    failed: Arc<AtomicBool>,
}
impl IMFMediaEngineNotify_Impl for Events_Impl {
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> windows_core::Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            self.failed.store(true, Ordering::Relaxed);
        }
        self.ctx.request_repaint();
        Ok(())
    }
}
struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}
struct Child(HWND);
impl Drop for Child {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
pub struct Player {
    engine: IMFMediaEngine,
    child: Child,
    last: Option<[i32; 4]>,
    failed: Arc<AtomicBool>,
    _runtime: Runtime,
}
impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
        }
    }
}
fn clock(time: f64) -> String {
    let s = time.max(0.) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}
impl Player {
    pub fn new(ctx: &Context, hwnd: isize, path: &Path) -> anyhow::Result<Self> {
        let uri = url::Url::from_file_path(path)
            .map_err(|_| anyhow::anyhow!("Select a local media file."))?;
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let runtime = Runtime;
            let child = Child(CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WS_CHILD | WS_CLIPSIBLINGS | WS_DISABLED,
                0,
                0,
                1,
                1,
                Some(HWND(hwnd as _)),
                None,
                None,
                None,
            )?);
            let failed = Arc::new(AtomicBool::new(false));
            let notify: IMFMediaEngineNotify = Events {
                ctx: ctx.clone(),
                failed: failed.clone(),
            }
            .into();
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.unwrap();
            attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            attrs.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, child.0.0 as u64)?;
            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let player = Self {
                engine: factory.CreateInstance(0, &attrs)?,
                child,
                last: None,
                failed,
                _runtime: runtime,
            };
            player
                .engine
                .SetPreload(MF_MEDIA_ENGINE_PRELOAD_AUTOMATIC)?;
            player.engine.SetVolume(0.5)?;
            player.engine.SetSource(&BSTR::from(uri.as_str()))?;
            player.engine.Load()?;
            Ok(player)
        }
    }
    fn position(&mut self, area: Rect, scale: f32) -> windows_core::Result<()> {
        unsafe {
            let (mut width, mut height) = (0, 0);
            self.engine
                .GetNativeVideoSize(Some(&mut width), Some(&mut height))?;
            if width == 0 || height == 0 {
                return Ok(());
            }
            let ratio = (area.width() / width as f32).min(area.height() / height as f32);
            let size = vec2(width as f32, height as f32) * ratio * scale;
            let pos = area.center() * scale - size * 0.5;
            let bounds = [
                pos.x.round() as i32,
                pos.y.round() as i32,
                size.x.round() as i32,
                size.y.round() as i32,
            ];
            if self.last == Some(bounds) {
                return Ok(());
            }
            let [x, y, w, h] = bounds;
            SetWindowPos(
                self.child.0,
                None,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOZORDER,
            )?;
            if let Ok(ex) = self.engine.cast::<IMFMediaEngineEx>() {
                let dest = RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                };
                ex.UpdateVideoStream(None, Some(&dest), None)?;
            }
            self.last = Some(bounds);
        }
        Ok(())
    }
    pub fn draw(&mut self, ui: &mut Ui, t: p::Palette) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.failed.load(Ordering::Relaxed),
            "The Windows media engine cannot play this file or codec."
        );
        let height = (ui.available_height() - 102.).max(80.);
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter().rect_filled(area, p::CARD, t.panel);
        unsafe {
            let paused = self.engine.IsPaused().as_bool();
            if self.engine.HasVideo().as_bool() && self.engine.GetReadyState() > 0 {
                self.position(area, ui.ctx().pixels_per_point())?;
            } else {
                ui.painter().text(
                    area.center(),
                    Align2::CENTER_CENTER,
                    "\u{e8d6}",
                    p::symbol(64.),
                    t.accent,
                );
            }
            let duration = self.engine.GetDuration();
            let mut time = self.engine.GetCurrentTime().max(0.);
            ui.horizontal(|ui| -> windows_core::Result<()> {
                if p::primary(ui, t, if paused { "Play" } else { "Pause" }).clicked()
                    || ui.input(|i| i.key_pressed(Key::Space))
                {
                    if paused {
                        if self.engine.IsEnded().as_bool() {
                            self.engine.SetCurrentTime(0.)?;
                        }
                        self.engine.Play()?;
                    } else {
                        self.engine.Pause()?;
                    }
                }
                ui.label(format!("{} / {}", clock(time), clock(duration)));
                let muted = self.engine.GetMuted().as_bool();
                if ui.button(if muted { "Unmute" } else { "Mute" }).clicked() {
                    self.engine.SetMuted(!muted)?;
                }
                let mut volume = (self.engine.GetVolume() * 100.).round();
                ui.spacing_mut().slider_width = (ui.available_width() - 92.).clamp(90., 252.);
                if ui
                    .add(Slider::new(&mut volume, 0.0..=100.).suffix("%").step_by(1.))
                    .changed()
                {
                    self.engine.SetVolume(volume / 100.)?;
                }
                Ok(())
            })
            .inner?;
            if duration.is_finite() && duration > 0. {
                ui.spacing_mut().slider_width = ui.available_width() - 4.;
                if ui
                    .add(
                        Slider::new(&mut time, 0.0..=duration)
                            .show_value(false)
                            .trailing_fill(true),
                    )
                    .changed()
                {
                    self.engine.SetCurrentTime(time)?;
                }
            }
            if !paused {
                ui.ctx().request_repaint_after(Duration::from_millis(160));
            }
        }
        Ok(())
    }
}
