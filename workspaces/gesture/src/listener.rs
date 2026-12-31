use crate::{
    capture::{self, Event, Hold, Target},
    gesture::{Action, Button, Modifier, Outcome, Settings, Trigger},
};
use pulse_ui::{Latest, egui, native};
use std::{
    cell::RefCell,
    io,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

struct Gate {
    running: AtomicBool,
    revision: AtomicUsize,
}

impl Gate {
    fn current(&self, revision: usize) -> bool {
        self.running.load(Ordering::SeqCst) && self.revision.load(Ordering::SeqCst) == revision
    }
}

struct Completion {
    result: capture::Result,
    revision: usize,
    finished: Instant,
}

struct Hook {
    hold: Hold,
    trigger: Trigger,
    timer: usize,
    serial: usize,
    send: SyncSender<Completion>,
    gate: Arc<Gate>,
}

thread_local! {
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

fn foreground() -> Option<Target> {
    unsafe {
        let window = GetForegroundWindow();
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(window, &mut pid);
        (tid != 0 && pid != 0 && pid != std::process::id()).then_some(Target {
            window: window as isize,
            pid,
            tid,
        })
    }
}

fn held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}

fn extra_modifier() -> bool {
    held(VK_MENU) || held(VK_LWIN) || held(VK_RWIN)
}

impl Hook {
    fn target(&self) -> Option<Target> {
        let correct = match self.trigger.modifier {
            Modifier::Control => held(VK_CONTROL) && !held(VK_SHIFT),
            Modifier::Shift => held(VK_SHIFT) && !held(VK_CONTROL),
            Modifier::Both => held(VK_SHIFT) && held(VK_CONTROL),
        };
        if !correct || extra_modifier() {
            return None;
        }
        foreground()
    }

    fn step(&mut self, event: Event, target: Option<Target>) -> bool {
        let now = Instant::now();
        let (swallow, result) = self.hold.step(event, target, now);
        if let Some(result) = result {
            self.serial = self.serial.wrapping_add(1).max(1);
            self.gate.revision.store(self.serial, Ordering::SeqCst);
            let _ = self.send.try_send(Completion {
                result,
                revision: self.serial,
                finished: now,
            });
        }
        if !self.hold.tracking() && self.timer != 0 {
            unsafe { KillTimer(null_mut(), self.timer) };
            self.timer = 0;
        }
        swallow
    }

    fn mouse(&mut self, msg: u32, data: &MSLLHOOKSTRUCT) -> bool {
        if !self.gate.running.load(Ordering::SeqCst)
            || data.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0
        {
            return false;
        }
        let (down, up) = match self.trigger.button {
            Button::Right => (WM_RBUTTONDOWN, WM_RBUTTONUP),
            Button::Middle => (WM_MBUTTONDOWN, WM_MBUTTONUP),
        };
        let interrupts = matches!(
            msg,
            WM_LBUTTONDOWN
                | WM_MBUTTONDOWN
                | WM_RBUTTONDOWN
                | WM_XBUTTONDOWN
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
        );
        if interrupts {
            self.gate.revision.store(0, Ordering::SeqCst);
        }
        if !self.hold.tracking() && msg != down && msg != up {
            return false;
        }
        let point = || [data.pt.x as f32, data.pt.y as f32];
        if msg == down {
            let other = if self.trigger.button == Button::Right {
                VK_MBUTTON
            } else {
                VK_RBUTTON
            };
            let mut target = self.target().filter(|_| {
                ![other, VK_LBUTTON, VK_XBUTTON1, VK_XBUTTON2]
                    .into_iter()
                    .any(held)
            });
            if target.is_some() && self.timer == 0 {
                // Check for a released modifier even when the pointer is stationary.
                self.timer = unsafe { SetTimer(null_mut(), 0, 25, None) };
                if self.timer == 0 {
                    target = None;
                }
            }
            return self.step(Event::Down(point()), target);
        }
        if msg == up {
            let target = self.hold.tracking().then(|| self.target()).flatten();
            return self.step(Event::Up(point()), target);
        }
        if interrupts {
            self.step(Event::Check, None);
        } else if msg == WM_MOUSEMOVE {
            self.step(Event::Move(point()), self.target());
        }
        false
    }
}

unsafe extern "system" fn on_mouse(code: i32, message: usize, data: isize) -> isize {
    if code == HC_ACTION as i32 && data != 0 {
        // The low-level mouse hook runs on the thread that installed it.
        let swallowed = HOOK.with(|slot| {
            slot.try_borrow_mut()
                .ok()
                .as_mut()
                .and_then(|h| h.as_mut())
                .is_some_and(|h| {
                    h.mouse(message as u32, unsafe { &*(data as *const MSLLHOOKSTRUCT) })
                })
        });
        if swallowed {
            return 1;
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, message, data) }
}

fn pump(hook: Hook, ready: SyncSender<io::Result<u32>>) {
    let gate = hook.gate.clone();
    unsafe {
        let mut msg = MSG::default();
        PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
        let handle = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), GetModuleHandleW(null()), 0);
        if handle.is_null() {
            let _ = ready.send(Err(io::Error::last_os_error()));
            return;
        }
        HOOK.set(Some(hook));
        if ready.send(Ok(GetCurrentThreadId())).is_ok() {
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if msg.message == WM_TIMER {
                    HOOK.with_borrow_mut(|slot| {
                        if let Some(h) = slot
                            && h.timer == msg.wParam
                        {
                            h.step(Event::Check, h.target());
                        }
                    });
                }
            }
        }
        gate.running.store(false, Ordering::SeqCst);
        UnhookWindowsHookEx(handle);
        if let Some(h) = HOOK.take()
            && h.timer != 0
        {
            KillTimer(null_mut(), h.timer);
        }
    }
}

fn key_event(key: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                ..Default::default()
            },
        },
    }
}

fn deliver(
    action: Action,
    target: Target,
    gate: &Gate,
    revision: usize,
    finished: Instant,
) -> &'static str {
    let key = match action {
        Action::Preview => return "Recognition only",
        Action::Find => VK_F,
        Action::ZoomIn => VK_OEM_PLUS,
        Action::ZoomOut => VK_OEM_MINUS,
        Action::ResetZoom => VK_0,
    };
    let batch = [
        key_event(VK_CONTROL, false),
        key_event(key, false),
        key_event(key, true),
        key_event(VK_CONTROL, true),
    ];
    loop {
        if !gate.current(revision) || foreground() != Some(target) {
            return "Cancelled: focus or input changed";
        }
        if finished.elapsed() > Duration::from_millis(950) {
            return "Not sent: release modifiers after the button";
        }
        if extra_modifier() || held(key) {
            return "Not sent: another key or button is held";
        }
        // The worker can see the button-up notification before Windows updates key state.
        if [VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2]
            .into_iter()
            .any(held)
        {
            if finished.elapsed() >= Duration::from_millis(50) {
                return "Not sent: a mouse button is held";
            }
            thread::sleep(Duration::from_millis(5));
            continue;
        }
        if !held(VK_CONTROL) && !held(VK_SHIFT) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    unsafe {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(target.tid, &mut info) == 0
            || info.hwndActive as isize != target.window
            || !info.hwndMenuOwner.is_null()
            || !info.hwndCapture.is_null()
            || !info.hwndMoveSize.is_null()
            || !gate.current(revision)
            || extra_modifier()
            || held(VK_CONTROL)
            || held(VK_SHIFT)
            || foreground() != Some(target)
        {
            return "Not sent: app no longer ready";
        }
        let sent = SendInput(
            batch.len() as u32,
            batch.as_ptr(),
            size_of::<INPUT>() as i32,
        );
        if sent == batch.len() as u32 {
            return "Sent";
        }
        if sent > 0 {
            let cleanup = if sent == 2 { &batch[2..] } else { &batch[3..] };
            SendInput(
                cleanup.len() as u32,
                cleanup.as_ptr(),
                size_of::<INPUT>() as i32,
            );
        }
    }
    "Windows blocked the shortcut; not retried"
}

fn recognize(job: Completion, gate: &Gate, settings: &Settings, armed: bool) -> String {
    let capture::Result::Finished(target, stroke) = job.result else {
        return "Cancelled. Keep the app and modifier unchanged until button release.".into();
    };
    let shape = match stroke.normalize() {
        Ok(shape) => shape,
        Err(message) => return message.into(),
    };
    let Some(path) = native::executable(target.pid) else {
        return "Couldn’t identify the foreground app. Nothing sent.".into();
    };
    let Some(app) = path.file_name().and_then(|s| s.to_str()) else {
        return "Unknown foreground app. Nothing sent.".into();
    };
    let outcome = settings.recognize(&shape, app);
    let result = outcome.describe(settings);
    if let Some(action) = settings.shortcut(outcome, app, armed) {
        let status = deliver(action, target, gate, job.revision, job.finished);
        format!("{result}  ·  {}  ·  {status}", action.label())
    } else if let Outcome::Match(i, _) = outcome {
        format!(
            "{result}  ·  Preview: {}",
            settings.bindings[i].action.label()
        )
    } else {
        result
    }
}

pub struct Listener {
    gate: Arc<Gate>,
    id: u32,
    thread: Option<JoinHandle<()>>,
    pub updates: Arc<Latest<String>>,
    pub armed: bool,
}

impl Listener {
    pub fn start(ctx: &egui::Context, settings: Settings, armed: bool) -> io::Result<Self> {
        let gate = Arc::new(Gate {
            running: AtomicBool::new(true),
            revision: AtomicUsize::new(0),
        });
        let updates = Latest::new(ctx);
        let (send, receive) = mpsc::sync_channel::<Completion>(1);
        let hook = Hook {
            hold: Hold::default(),
            trigger: settings.trigger,
            timer: 0,
            serial: 0,
            send,
            gate: gate.clone(),
        };
        let output = updates.clone();
        let guard = gate.clone();
        thread::Builder::new()
            .name("Gesture recognition".into())
            .spawn(move || {
                while let Ok(job) = receive.recv() {
                    if !guard.running.load(Ordering::SeqCst) {
                        break;
                    }
                    output.post(recognize(job, &guard, &settings, armed));
                }
                output.post("Listener stopped.".into());
            })?;
        let (ready, start) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("Gesture button".into())
            .spawn(move || pump(hook, ready))?;
        let id = start.recv().map_err(io::Error::other)??;
        Ok(Self {
            gate,
            id,
            thread: Some(thread),
            updates,
            armed,
        })
    }

    pub fn running(&self) -> bool {
        self.gate.running.load(Ordering::SeqCst)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if self.gate.running.swap(false, Ordering::SeqCst) {
            unsafe { PostThreadMessageW(self.id, WM_QUIT, 0, 0) };
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}
