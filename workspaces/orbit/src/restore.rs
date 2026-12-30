use crate::{
    desktop::{self, Window},
    favorites::Review,
    project::{self, Approval, Bounds, Desktop, Display, Placement, Slot, State},
};
use pulse_ui::native;
use std::{
    fs,
    mem::size_of,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND as ComWindow},
        System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
            CoUninitialize,
        },
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
            FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS, FOS_PATHMUSTEXIST, FileOpenDialog,
            IFileOpenDialog, IVirtualDesktopManager, SIGDN_FILESYSPATH, VirtualDesktopManager,
        },
    },
    core::{HRESULT, PCWSTR, Result as WinResult, w},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_NO_MORE_FILES, GetLastError, HWND, INVALID_HANDLE_VALUE, POINT, RECT,
    },
    Graphics::Gdi::*,
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, GetDriveTypeW,
    },
    System::{Diagnostics::ToolHelp::*, WindowsProgramming::DRIVE_FIXED},
    UI::WindowsAndMessaging::*,
};

fn sta<T>(job: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|e| e.to_string())?;
    let result = job();
    unsafe { CoUninitialize() };
    result
}

pub struct Windows(IVirtualDesktopManager);

pub fn on_desktop<T>(job: impl FnOnce(&Windows) -> Result<T, String>) -> Result<T, String> {
    sta(|| {
        let manager = unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) }
            .map_err(|e| format!("Cannot identify the current desktop: {e}"))?;
        job(&Windows(manager))
    })
}

fn file_picker(owner: isize, title: PCWSTR) -> WinResult<Option<PathBuf>> {
    unsafe {
        let picker: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
        picker.SetTitle(title)?;
        picker.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("Windows applications"),
            pszSpec: w!("*.exe"),
        }])?;
        picker.SetOptions(
            picker.GetOptions()?
                | FOS_FORCEFILESYSTEM
                | FOS_FILEMUSTEXIST
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_NODEREFERENCELINKS
                | FOS_DONTADDTORECENT,
        )?;
        if let Err(e) = picker.Show(Some(ComWindow(owner as _))) {
            if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(None);
            }
            return Err(e);
        }
        let name = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.as_ptr().cast()));
        Ok(Some(PathBuf::from(path?)))
    }
}

fn pick(owner: isize, title: PCWSTR) -> Result<Option<PathBuf>, String> {
    sta(|| file_picker(owner, title).map_err(|e| e.to_string()))
}

pub fn pick_favorite(owner: isize) -> Result<Option<PathBuf>, String> {
    pick(owner, w!("Choose a trusted desktop app for Quick launch"))
}

pub fn choose(owner: isize, image: &str) -> Result<Option<Approval>, String> {
    let Some(path) = pick(
        owner,
        w!("Choose the saved application for this restore only"),
    )?
    else {
        return Ok(None);
    };
    let approval = Approval::selected(image, path)?;
    local_file(approval.path())?;
    Ok(Some(approval))
}

// Check the drive and each component before following the path. Never touch
// an executable just because it appeared in a saved list or project.
pub fn local_file(path: &Path) -> Result<fs::File, String> {
    let path_text = path.to_str().ok_or("Invalid application path.")?;
    if !project::launchable(path_text) {
        return Err(
            "Choose a desktop .exe, not a link, script, command host or network path.".into(),
        );
    }
    let root: Vec<_> = path_text[..3].encode_utf16().chain([0]).collect();
    if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
        return Err("Only applications on a fixed local drive can be started.".into());
    }
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = fs::symlink_metadata(part).map_err(|e| e.to_string())?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("Links and redirected directories cannot be approved.".into());
        }
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| format!("Cannot open the application: {e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Choose a regular application file, not a link.".into());
    }
    let real = path.canonicalize().map_err(|e| e.to_string())?;
    let real = real.to_string_lossy();
    if real.strip_prefix(r"\\?\").unwrap_or(&real).to_lowercase() != path_text.to_lowercase() {
        return Err("Choose the application itself, not an alias or redirected path.".into());
    }
    Ok(file)
}

pub fn running(image: &str) -> Result<bool, String> {
    let name = image.rsplit('\\').next().unwrap_or(image);
    let unavailable = "Cannot check running apps. Open this app manually.";
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if list == INVALID_HANDLE_VALUE {
            return Err(unavailable.into());
        }
        let mut process = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(list, &mut process);
        let result = loop {
            if more == 0 {
                break if GetLastError() == ERROR_NO_MORE_FILES {
                    Ok(false)
                } else {
                    Err(unavailable.into())
                };
            }
            if desktop::wide_string(&process.szExeFile).to_lowercase() == name
                && native::executable(process.th32ProcessID)
                    .is_none_or(|exe| exe.to_string_lossy().to_lowercase() == image)
            {
                break Ok(true);
            }
            more = Process32NextW(list, &mut process);
        };
        CloseHandle(list);
        result
    }
}

// Keep the checked file locked against writes and replacement through spawn.
fn spawn(path: &Path, _guard: fs::File) -> Result<(), String> {
    std::process::Command::new(path)
        .current_dir(path.parent().ok_or("No application folder.")?)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Unable to start the approved application: {e}"))
}

pub fn start_favorite(review: Review) -> Result<(), String> {
    let guard = review.locked_file()?;
    spawn(review.app().path(), guard)
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    data: isize,
) -> i32 {
    unsafe { &mut *(data as *mut Vec<HMONITOR>) }.push(monitor);
    1
}

fn monitor(handle: HMONITOR) -> Option<Display> {
    let info = desktop::monitor_info(handle)?;
    let name = desktop::display_name(&info);
    let mut device = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    unsafe {
        EnumDisplayDevicesW(
            info.szDevice.as_ptr(),
            0,
            &mut device,
            EDD_GET_DEVICE_INTERFACE_NAME,
        )
    };
    let id = desktop::wide_string(&device.DeviceID);
    let area = info.monitorInfo.rcWork;
    let screen = info.monitorInfo.rcMonitor;
    let size = [area.right - area.left, area.bottom - area.top];
    (size[0] > 0 && size[1] > 0).then(|| Display {
        id: if id.is_empty() { name.clone() } else { id },
        name,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        origin: [screen.left, screen.top],
        work_origin: [area.left, area.top],
        size,
    })
}

fn read_placement(hwnd: HWND) -> Result<WINDOWPLACEMENT, String> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    if unsafe { GetWindowPlacement(hwnd, &mut placement) } == 0 {
        return Err("Windows could not read this window's placement.".into());
    }
    Ok(placement)
}

fn tool_window(hwnd: HWND) -> bool {
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 }
}

// WINDOWPLACEMENT uses workspace coordinates for ordinary top-level windows
// and screen coordinates for tool windows. Avoid taskbar drift between saves.
fn origin(display: &Display, tool: bool) -> [i32; 2] {
    if tool {
        display.work_origin
    } else {
        display.origin
    }
}

fn bounds(rect: RECT, origin: [i32; 2]) -> Bounds {
    Bounds {
        x: rect.left.saturating_sub(origin[0]),
        y: rect.top.saturating_sub(origin[1]),
        width: rect.right.saturating_sub(rect.left),
        height: rect.bottom.saturating_sub(rect.top),
    }
}

fn capture_geometry(
    placement: WINDOWPLACEMENT,
    rect: Option<RECT>,
    display: &Display,
    tool: bool,
) -> (State, Bounds) {
    let state = match placement.showCmd as i32 {
        SW_SHOWMINIMIZED | SW_SHOWMINNOACTIVE | SW_MINIMIZE => {
            if placement.flags & WPF_RESTORETOMAXIMIZED != 0 {
                State::MinimizedFromMaximized
            } else {
                State::Minimized
            }
        }
        SW_SHOWMAXIMIZED => State::Maximized,
        _ => State::Normal,
    };
    let bounds = match (state, rect) {
        (State::Normal, Some(rect)) => bounds(rect, display.work_origin),
        _ => bounds(placement.rcNormalPosition, origin(display, tool)),
    };
    (state, bounds)
}

fn capture_window(window: Window, displays: &[Display]) -> Result<Slot, String> {
    let hwnd = window.handle as HWND;
    let display = displays
        .iter()
        .find(|d| d.name == window.screen)
        .ok_or("The display changed during capture.")?;
    let placement = read_placement(hwnd)?;
    let mut current = RECT::default();
    let rect = (unsafe { GetWindowRect(hwnd, &mut current) } != 0).then_some(current);
    let (state, bounds) = capture_geometry(placement, rect, display, tool_window(hwnd));
    if !window.valid() {
        return Err("Window closed during capture.".into());
    }
    let slot = Slot {
        image: window.key,
        title: window.title,
        class: window.class,
        screen: display.name.clone(),
        monitor: display.id.clone(),
        work_size: display.size,
        bounds,
        state,
    };
    if !slot.valid() {
        return Err("Application path or normal window bounds unavailable.".into());
    }
    Ok(slot)
}

pub struct Capture {
    pub slots: Vec<Slot>,
    pub skipped: Vec<String>,
}

pub fn capture(desktop: &Windows) -> Result<Capture, String> {
    let displays = desktop.displays()?;
    let mut slots = Vec::new();
    let mut skipped = Vec::new();
    for window in desktop.windows()?.into_iter().filter(|w| w.here) {
        let name = window.app.clone();
        match capture_window(window, &displays) {
            Ok(slot) => slots.push(slot),
            Err(e) => skipped.push(format!("{name}: {e}")),
        }
    }
    Ok(Capture { slots, skipped })
}

fn placement_request(p: &Placement, tool: bool) -> WINDOWPLACEMENT {
    let [ox, oy] = origin(&p.display, tool);
    let left = ox + p.bounds.x;
    let top = oy + p.bounds.y;
    let mut flags = WPF_ASYNCWINDOWPLACEMENT;
    let show = match p.state {
        State::Normal => SW_SHOWNOACTIVATE,
        State::Maximized => SW_SHOWMAXIMIZED,
        State::Minimized => SW_SHOWMINNOACTIVE,
        State::MinimizedFromMaximized => {
            flags |= WPF_RESTORETOMAXIMIZED;
            SW_SHOWMINIMIZED
        }
    };
    WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        flags,
        showCmd: show as u32,
        ptMinPosition: POINT { x: -1, y: -1 },
        ptMaxPosition: POINT { x: -1, y: -1 },
        rcNormalPosition: RECT {
            left,
            top,
            right: left + p.bounds.width,
            bottom: top + p.bounds.height,
        },
    }
}

fn placed(hwnd: HWND, p: &Placement, expected: RECT) -> bool {
    let Ok(current) = read_placement(hwnd) else {
        return false;
    };
    let state = match p.state {
        State::Normal => SW_SHOWNORMAL,
        State::Maximized => SW_SHOWMAXIMIZED,
        State::Minimized | State::MinimizedFromMaximized => SW_SHOWMINIMIZED,
    };
    let actual = current.rcNormalPosition;
    current.showCmd == state as u32
        && desktop::display(hwnd) == p.display.name
        && (actual.left.abs_diff(expected.left) <= 12
            && actual.top.abs_diff(expected.top) <= 12
            && actual.right.abs_diff(expected.right) <= 12
            && actual.bottom.abs_diff(expected.bottom) <= 12)
}

impl Desktop for Windows {
    fn windows(&self) -> Result<Vec<Window>, String> {
        let mut windows = desktop::snapshot(Some(&self.0))?;
        for window in &mut windows {
            window.here &= unsafe {
                self.0
                    .IsWindowOnCurrentVirtualDesktop(ComWindow(window.handle as _))
            }
            .is_ok_and(|v| v.as_bool());
        }
        Ok(windows)
    }

    fn displays(&self) -> Result<Vec<Display>, String> {
        let mut handles: Vec<HMONITOR> = Vec::new();
        if unsafe {
            EnumDisplayMonitors(
                null_mut(),
                null(),
                Some(collect_monitor),
                (&mut handles as *mut _) as isize,
            )
        } == 0
        {
            return Err("Cannot read the connected displays.".into());
        }
        let displays: Vec<_> = handles.into_iter().filter_map(monitor).collect();
        if displays.is_empty() {
            return Err("No usable display found. Check Windows display settings.".into());
        }
        Ok(displays)
    }

    fn running(&self, image: &str) -> Result<bool, String> {
        running(image)
    }

    fn start(&self, approval: &Approval) -> Result<(), String> {
        let path = approval.path();
        let guard = local_file(path)?;
        if self.running(&path.to_string_lossy().to_lowercase())? {
            return Err("Application started since review. Review again.".into());
        }
        spawn(path, guard)
    }

    fn place(&self, window: &Window, placement: &Placement) -> Result<(), String> {
        let hwnd = window.handle as HWND;
        if !window.valid()
            || native::executable(window.pid)
                .is_none_or(|exe| exe.to_string_lossy().to_lowercase() != window.key)
            || desktop::class_name(hwnd) != window.class
            || unsafe { IsWindowVisible(hwnd) == 0 || IsHungAppWindow(hwnd) != 0 }
            || !unsafe { self.0.IsWindowOnCurrentVirtualDesktop(ComWindow(hwnd)) }
                .is_ok_and(|v| v.as_bool())
        {
            return Err("Window closed, changed desktops or stopped responding.".into());
        }
        let request = placement_request(placement, tool_window(hwnd));
        let send = |request: &WINDOWPLACEMENT| {
            if !window.valid() || unsafe { SetWindowPlacement(hwnd, request) } == 0 {
                Err("Windows denied the placement. Check the app's permissions.".to_owned())
            } else {
                Ok(())
            }
        };
        if placement.state == State::Maximized && desktop::display(hwnd) != placement.display.name {
            send(&WINDOWPLACEMENT {
                showCmd: SW_SHOWNOACTIVATE as u32,
                ..request
            })?;
        }
        send(&request)?;
        for _ in 0..16 {
            if window.valid() && placed(hwnd, placement, request.rcNormalPosition) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Err("Could not confirm the requested size, display or state. Check the app.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimized_and_maximized_windows_keep_normal_bounds_without_taskbar_drift() {
        let display = Display {
            id: "external".into(),
            name: "Display 2".into(),
            primary: false,
            origin: [-1600, 0],
            work_origin: [-1600, 40],
            size: [1600, 860],
        };
        let normal = RECT {
            left: -1500,
            top: 20,
            right: -700,
            bottom: 620,
        };
        let icon = RECT {
            left: -32000,
            top: -32000,
            right: -31900,
            bottom: -31900,
        };
        for (show, flags, state) in [
            (SW_SHOWMINIMIZED, 0, State::Minimized),
            (
                SW_SHOWMINIMIZED,
                WPF_RESTORETOMAXIMIZED,
                State::MinimizedFromMaximized,
            ),
            (SW_SHOWMAXIMIZED, 0, State::Maximized),
        ] {
            let saved = WINDOWPLACEMENT {
                showCmd: show as u32,
                flags,
                rcNormalPosition: normal,
                ..Default::default()
            };
            let (actual, bounds) = capture_geometry(saved, Some(icon), &display, false);
            assert_eq!(actual, state);
            assert_eq!(
                bounds,
                Bounds {
                    x: 100,
                    y: 20,
                    width: 800,
                    height: 600
                }
            );
            let dest = Placement {
                display: display.clone(),
                state,
                bounds,
                fallback: false,
            };
            let restored = placement_request(&dest, false);
            assert_eq!(
                (
                    restored.rcNormalPosition.left,
                    restored.rcNormalPosition.top
                ),
                (-1500, 20)
            );
            assert_eq!(restored.flags & WPF_RESTORETOMAXIMIZED, flags);
            assert_eq!(placement_request(&dest, true).rcNormalPosition.top, 60);
        }
    }
}
