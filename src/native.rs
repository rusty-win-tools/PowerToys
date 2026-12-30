use crate::desktop::{Bounds, Desktop, Display, State, Window, WindowId};
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::{
        Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Gdi::*,
    },
    UI::WindowsAndMessaging::*,
};

fn error(action: &str) -> String {
    format!("{action}: {}", io::Error::last_os_error())
}

fn bounds(r: RECT) -> Option<Bounds> {
    let w = r.right.checked_sub(r.left)?;
    let h = r.bottom.checked_sub(r.top)?;
    (w > 0 && h > 0).then_some(Bounds {
        x: r.left,
        y: r.top,
        w,
        h,
    })
}

pub struct Windows;

// Both enumeration APIs call back synchronously with the local Vec passed as LPARAM.
unsafe extern "system" fn collect_display(m: HMONITOR, _: HDC, _: *mut RECT, data: isize) -> i32 {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(m, &mut info) } != 0
        && let Some(work) = bounds(info.rcWork)
        && work.w >= 6
        && work.h >= 6
    {
        unsafe { &mut *(data as *mut Vec<Display>) }.push(Display {
            handle: m as isize,
            work,
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    1
}

unsafe extern "system" fn collect_window(hwnd: HWND, data: isize) -> i32 {
    if let Some(id) = Windows.identity(hwnd as isize)
        && let Some(window) = Windows.inspect(id)
    {
        unsafe { &mut *(data as *mut Vec<Window>) }.push(window);
    }
    1
}

pub fn windows() -> Result<Vec<Window>, String> {
    let mut list = Vec::<Window>::new();
    if unsafe { EnumWindows(Some(collect_window), (&raw mut list) as isize) } == 0 {
        return Err(error("Could not list windows"));
    }
    Ok(list)
}

const FLAGS: u32 = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;

impl Desktop for Windows {
    fn identity(&self, handle: isize) -> Option<WindowId> {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(handle as HWND, &mut process) };
        if thread == 0 || process == 0 || process == std::process::id() {
            return None;
        }
        let class = unsafe { GetClassLongW(handle as HWND, GCW_ATOM) };
        (class != 0).then_some(WindowId {
            handle,
            process,
            thread,
            class,
        })
    }

    fn inspect(&self, id: WindowId) -> Option<Window> {
        let hwnd = id.handle as HWND;
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if self.identity(id.handle) != Some(id)
                || IsWindowVisible(hwnd) == 0
                || style & WS_EX_TOOLWINDOW != 0
                || !GetWindow(hwnd, GW_OWNER).is_null()
                || GetShellWindow() == hwnd
            {
                return None;
            }
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
            let mut title = [0; 512];
            let mut rect = RECT::default();
            if cloaked != 0 || GetWindowRect(hwnd, &mut rect) == 0 {
                return None;
            }
            let len = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
            if len <= 0 {
                return None;
            }
            let title = String::from_utf16_lossy(&title[..len as usize]).replace(['\r', '\n'], " ");
            let state = if IsIconic(hwnd) != 0 {
                State::Minimized
            } else if IsZoomed(hwnd) != 0 {
                State::Maximized
            } else {
                State::Normal
            };
            Some(Window {
                id,
                title,
                bounds: bounds(rect)?,
                state,
                top: style & WS_EX_TOPMOST != 0,
            })
        }
    }

    fn displays(&self) -> Result<Vec<Display>, String> {
        let mut list = Vec::<Display>::new();
        if unsafe {
            EnumDisplayMonitors(
                null_mut(),
                null(),
                Some(collect_display),
                (&raw mut list) as isize,
            )
        } == 0
            || list.is_empty()
        {
            return Err("No usable displays found. Check your monitors and refresh.".into());
        }
        list.sort_by_key(|d| (!d.primary, d.work.x, d.work.y));
        Ok(list)
    }

    fn set_top(&self, id: WindowId, enabled: bool) -> Result<(), String> {
        let after = if enabled {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        if unsafe {
            SetWindowPos(
                id.handle as HWND,
                after,
                0,
                0,
                0,
                0,
                FLAGS | SWP_NOMOVE | SWP_NOSIZE,
            )
        } == 0
        {
            return Err(error("Windows could not change this pin"));
        }
        Ok(())
    }

    fn place(&self, id: WindowId, r: Bounds) -> Result<(), String> {
        if unsafe {
            SetWindowPos(
                id.handle as HWND,
                null_mut(),
                r.x,
                r.y,
                r.w,
                r.h,
                FLAGS | SWP_NOZORDER,
            )
        } == 0
        {
            return Err(error("Windows could not place this window"));
        }
        Ok(())
    }
}

pub fn cursor() -> Result<(i32, i32), String> {
    let mut point = POINT::default();
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return Err(error("Pointer unavailable"));
    }
    Ok((point.x, point.y))
}

pub fn pixel() -> Result<[u8; 3], String> {
    let (x, y) = cursor()?;
    let value = unsafe {
        let dc = GetDC(null_mut());
        if dc.is_null() {
            return Err(error("Desktop unavailable"));
        }
        let value = GetPixel(dc, x, y);
        ReleaseDC(null_mut(), dc);
        value
    };
    if value == CLR_INVALID {
        return Err("Cannot sample this pixel. Try a different window or display.".into());
    }
    let [r, g, b, _] = value.to_le_bytes();
    Ok([r, g, b])
}
