use pulse_ui::{
    Latest,
    egui::{Context, Rect, pos2},
    native,
};
use std::{
    collections::HashMap,
    mem::size_of,
    sync::{Arc, mpsc},
};
use windows::Win32::{
    Foundation::HWND as ComWindow,
    System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    },
    UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager},
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT, SIZE},
    Graphics::{Dwm::*, Gdi::*},
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_MENU},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub handle: isize,
    pub pid: u32,
    pub title: String,
    pub class: String,
    pub app: String,
    pub key: String,
    pub screen: String,
    pub desktop: String,
    pub here: bool,
    pub minimized: bool,
    pub search: String,
}

impl Window {
    pub fn valid(&self) -> bool {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(self.handle as HWND, &mut pid) != 0 && pid == self.pid }
    }
    pub fn activate(&self) -> bool {
        self.valid() && native::activate(self.handle)
    }
    pub fn minimize(&self) -> bool {
        self.valid() && unsafe { ShowWindowAsync(self.handle as HWND, SW_MINIMIZE) != 0 }
    }
    pub fn close(&self) -> bool {
        self.valid() && unsafe { PostMessageW(self.handle as HWND, WM_CLOSE, 0, 0) != 0 }
    }
}

pub fn alt_down() -> bool {
    unsafe { GetAsyncKeyState(i32::from(VK_MENU)) < 0 }
}

unsafe extern "system" fn collect(hwnd: HWND, data: isize) -> i32 {
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let app = style & WS_EX_APPWINDOW != 0;
        let mut pid = 0;
        if IsWindowVisible(hwnd) != 0
            && hwnd != GetShellWindow()
            && (app
                || (style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == 0
                    && GetWindow(hwnd, GW_OWNER).is_null()))
            && GetWindowThreadProcessId(hwnd, &mut pid) != 0
            && pid != std::process::id()
        {
            let entries = &mut *(data as *mut Vec<(HWND, u32)>);
            entries.push((hwnd, pid));
        }
    }
    1
}

pub fn monitor_info(screen: HMONITOR) -> Option<MONITORINFOEXW> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    (unsafe { GetMonitorInfoW(screen, &mut info.monitorInfo) } != 0).then_some(info)
}

pub fn wide_string(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

pub fn display_name(info: &MONITORINFOEXW) -> String {
    wide_string(&info.szDevice).replace(r"\\.\DISPLAY", "Display ")
}

pub fn display(hwnd: HWND) -> String {
    monitor_info(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
        .as_ref()
        .map(display_name)
        .unwrap_or_else(|| "Display".into())
}

pub fn class_name(hwnd: HWND) -> String {
    let mut class = [0u16; 256];
    unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    wide_string(&class)
}

pub fn snapshot(manager: Option<&IVirtualDesktopManager>) -> Result<Vec<Window>, String> {
    let mut handles: Vec<(HWND, u32)> = Vec::new();
    let mut processes = HashMap::new();
    if unsafe { EnumWindows(Some(collect), (&mut handles as *mut _) as isize) } == 0 {
        return Err("Windows could not enumerate open windows. Try refreshing.".into());
    }
    Ok(handles
        .into_iter()
        .filter_map(|(hwnd, pid)| unsafe {
            let mut title = [0u16; 1024];
            let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
            if n <= 0 {
                return None;
            }
            let title = String::from_utf16_lossy(&title[..n as usize]);
            let win = ComWindow(hwnd);
            let here = manager
                .and_then(|m| m.IsWindowOnCurrentVirtualDesktop(win).ok())
                .is_none_or(|b| b.as_bool());
            let mut flags = 0u32;
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&mut flags as *mut u32).cast(),
                4,
            );
            if flags != 0 && (here || flags & 1 != 0) {
                return None;
            }
            let desktop = if here {
                "This desktop".into()
            } else {
                manager
                    .and_then(|m| m.GetWindowDesktopId(win).ok())
                    .map(|id| format!("Desktop  {:04X}", id.data1 >> 16))
                    .unwrap_or("Other desktop".into())
            };
            let (app, key) = processes.entry(pid).or_insert_with(|| {
                let path = native::executable(pid);
                let name = path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| format!("Process {pid}"));
                let key = path
                    .map(|p| p.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                (name, key)
            });
            let screen = display(hwnd);
            let search = format!("{app} {title} {screen} {desktop} {pid}").to_lowercase();
            Some(Window {
                handle: hwnd as isize,
                pid,
                title,
                class: class_name(hwnd),
                app: app.clone(),
                key: key.clone(),
                screen,
                desktop,
                here,
                minimized: IsIconic(hwnd) != 0,
                search,
            })
        })
        .collect())
}

pub struct Catalog {
    pub result: Arc<Latest<Result<Vec<Window>, String>>>,
    refresh: mpsc::SyncSender<()>,
}
impl Catalog {
    pub fn start(ctx: &Context) -> Self {
        let result = Latest::new(ctx);
        let send = result.clone();
        let (refresh, events) = mpsc::sync_channel(1);
        std::thread::spawn(move || unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let manager: Option<IVirtualDesktopManager> =
                CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok();
            while events.recv().is_ok() {
                send.post(snapshot(manager.as_ref()));
            }
            drop(manager);
            if com {
                CoUninitialize();
            }
        });
        Self { result, refresh }
    }
    pub fn refresh(&self) {
        let _ = self.refresh.try_send(());
    }
}

fn fit(area: Rect, source: SIZE, scale: f32) -> Option<[i32; 4]> {
    if source.cx <= 0 || source.cy <= 0 || !area.is_positive() {
        return None;
    }
    let ratio = (area.width() / source.cx as f32).min(area.height() / source.cy as f32);
    let half = pos2(source.cx as f32, source.cy as f32).to_vec2() * (ratio * 0.5);
    let a = (area.center() - half) * scale;
    let b = (area.center() + half) * scale;
    Some([
        a.x.round() as i32,
        a.y.round() as i32,
        b.x.round() as i32,
        b.y.round() as i32,
    ])
}

struct Thumbnail {
    id: isize,
    size: Option<SIZE>,
    last: Option<[i32; 4]>,
}
impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            DwmUnregisterThumbnail(self.id);
        }
    }
}

#[derive(Default)]
pub struct Previews(HashMap<isize, Thumbnail>);
impl Previews {
    pub fn refresh_sizes(&mut self) {
        for thumb in self.0.values_mut() {
            thumb.size = None;
        }
    }

    pub fn sync(&mut self, destination: isize, visible: &HashMap<isize, Rect>, scale: f32) {
        self.0.retain(|id, _| visible.contains_key(id));
        for (&source, &area) in visible {
            if let std::collections::hash_map::Entry::Vacant(entry) = self.0.entry(source) {
                let mut id = 0;
                if unsafe { DwmRegisterThumbnail(destination as HWND, source as HWND, &mut id) } < 0
                {
                    continue;
                }
                entry.insert(Thumbnail {
                    id,
                    size: None,
                    last: None,
                });
            }
            let thumb = self.0.get_mut(&source).unwrap();
            let size = if let Some(size) = thumb.size {
                size
            } else {
                let mut size = SIZE::default();
                if unsafe { DwmQueryThumbnailSourceSize(thumb.id, &mut size) } < 0 {
                    self.0.remove(&source);
                    continue;
                }
                thumb.size = Some(size);
                size
            };
            let Some(bounds) = fit(area, size, scale) else {
                continue;
            };
            if thumb.last == Some(bounds) {
                continue;
            }
            let [left, top, right, bottom] = bounds;
            let settings = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY,
                fVisible: 1,
                opacity: 255,
                rcDestination: RECT {
                    left,
                    top,
                    right,
                    bottom,
                },
                ..Default::default()
            };
            if unsafe { DwmUpdateThumbnailProperties(thumb.id, &settings) } >= 0 {
                thumb.last = Some(bounds);
            } else {
                self.0.remove(&source);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumbnail_preserves_aspect_and_dpi() {
        let slot = Rect::from_min_max(pos2(10., 10.), pos2(210., 210.));
        assert_eq!(
            fit(slot, SIZE { cx: 1600, cy: 800 }, 1.5),
            Some([15, 90, 315, 240])
        );
        assert!(fit(slot, SIZE::default(), 1.).is_none());
    }
    #[test]
    #[ignore = "manual integration check: enumerates real desktop windows"]
    fn enumeration_excludes_own_process_and_hidden_shell_windows() {
        let list = snapshot(None).unwrap();
        assert!(
            list.iter()
                .all(|w| w.pid != std::process::id() && !w.title.is_empty())
        );
    }
}
