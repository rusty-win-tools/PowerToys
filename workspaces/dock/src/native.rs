use crate::{
    desk::{Change, Desk, Display, Endpoint, Peripheral, Rect, State, Window},
    restore::{Machine, Scan},
};
use anyhow::{Context, Result, ensure};
use std::{mem::size_of, ptr, thread, time::Duration};
use windows::{
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::*, FunctionDiscovery::PKEY_Device_FriendlyName,
            Properties::*,
        },
        Foundation::{DEVPROPKEY, ERROR_NO_MORE_ITEMS, HWND, LPARAM, POINT, RECT},
        Graphics::{Dwm::*, Gdi::*},
        Media::Audio::{Endpoints::IAudioEndpointVolume, *},
        System::{
            Com::{StructuredStorage::*, *},
            SystemInformation::GetLocalTime,
        },
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{BOOL, HSTRING, Interface, Owned, PCWSTR, PWSTR},
};

fn text(buf: &[u16]) -> String {
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn rect(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        w: r.right.saturating_sub(r.left),
        h: r.bottom.saturating_sub(r.top),
    }
}

fn displays() -> Result<Vec<(HMONITOR, Display)>> {
    unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // The enumerator calls synchronously; the borrowed list outlives every callback.
        unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) }.push(h);
        true.into()
    }
    let mut handles = Vec::<HMONITOR>::new();
    let mut output = vec![];
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM((&raw mut handles) as isize),
        )
        .ok()?;
        for h in handles {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            GetMonitorInfoW(h, (&raw mut info).cast()).ok()?;
            let mut panels = vec![];
            for index in 0.. {
                let mut dev = DISPLAY_DEVICEW {
                    cb: size_of::<DISPLAY_DEVICEW>() as u32,
                    ..Default::default()
                };
                if !EnumDisplayDevicesW(
                    PCWSTR(info.szDevice.as_ptr()),
                    index,
                    &mut dev,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
                .as_bool()
                {
                    break;
                }
                if dev.StateFlags.contains(DISPLAY_DEVICE_ACTIVE) {
                    panels.push((text(&dev.DeviceID).to_uppercase(), text(&dev.DeviceString)));
                }
            }
            panels.sort();
            let port = text(&info.szDevice);
            let id = if panels.is_empty() || panels.iter().any(|p| p.0.is_empty()) {
                format!("port:{port}")
            } else {
                panels
                    .iter()
                    .map(|p| p.0.as_str())
                    .collect::<Vec<_>>()
                    .join("|")
            };
            let name = panels
                .iter()
                .map(|p| p.1.as_str())
                .collect::<Vec<_>>()
                .join(" + ");
            let m = info.monitorInfo;
            output.push((
                h,
                Display {
                    id,
                    name: if name.is_empty() { port } else { name },
                    bounds: rect(m.rcMonitor),
                    work: rect(m.rcWork),
                    primary: m.dwFlags & MONITORINFOF_PRIMARY != 0,
                },
            ));
        }
    }
    output.sort_by_key(|(_, m)| (!m.primary, m.bounds.x, m.bounds.y));
    Ok(output)
}

fn read_window(hwnd: HWND, monitors: &[(HMONITOR, Display)]) -> Option<Window> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if pid == 0
            || pid == std::process::id()
            || hwnd == GetShellWindow()
            || !IsWindowVisible(hwnd).as_bool()
            || GetWindow(hwnd, GW_OWNER).is_ok()
            || ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 != 0
            || GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0
        {
            return None;
        }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
        .ok()?;
        let len = GetWindowTextLengthW(hwnd);
        if cloaked != 0 || !(1..=4096).contains(&len) {
            return None;
        }
        let mut title = vec![0; len as usize + 1];
        let mut class = [0; 256];
        if GetWindowTextW(hwnd, &mut title) == 0 || GetClassNameW(hwnd, &mut class) == 0 {
            return None;
        }
        let path = pulse_ui::native::executable(pid)?.to_str()?.to_owned();
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let (_, screen) = monitors.iter().find(|p| p.0 == monitor)?;
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        GetWindowPlacement(hwnd, &mut wp).ok()?;
        // WINDOWPLACEMENT uses workspace coordinates for non-tool windows. Do not mix in GetWindowRect.
        let mut normal = rect(wp.rcNormalPosition);
        normal.x = normal.x.checked_sub(screen.bounds.x)?;
        normal.y = normal.y.checked_sub(screen.bounds.y)?;
        let state = if IsIconic(hwnd).as_bool() {
            State::Minimized
        } else if IsZoomed(hwnd).as_bool() {
            State::Maximized
        } else {
            State::Normal
        };
        normal.valid().then(|| Window {
            path,
            title: text(&title),
            class: text(&class),
            display: screen.id.clone(),
            rect: normal,
            state,
            handle: hwnd.0 as isize,
            pid,
        })
    }
}

fn windows(screens: &[(HMONITOR, Display)]) -> Result<Vec<Window>> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        unsafe { &mut *(data.0 as *mut Vec<HWND>) }.push(hwnd);
        true.into()
    }
    let mut handles = Vec::<HWND>::new();
    unsafe { EnumWindows(Some(collect), LPARAM((&raw mut handles) as isize))? };
    let mut open: Vec<_> = handles
        .into_iter()
        .filter_map(|h| read_window(h, screens))
        .collect();
    open.sort_by(|a, b| (&a.path, &a.title).cmp(&(&b.path, &b.title)));
    Ok(open)
}

fn place(before: &Window, target: &Window, expected: &[Display]) -> Result<()> {
    let monitors = displays()?;
    ensure!(
        monitors.iter().map(|m| &m.1).eq(expected),
        "The display arrangement changed."
    );
    let dest = expected
        .iter()
        .find(|m| m.id == target.display)
        .context("Target display is absent")?;
    let hwnd = HWND(before.handle as *mut _);
    ensure!(
        read_window(hwnd, &monitors).as_ref() == Some(before),
        "Window changed or closed."
    );
    ensure!(
        before.state != State::Minimized && target.state != State::Minimized,
        "Window minimized."
    );
    let r = target.rect;
    let x = dest.bounds.x + r.x;
    let y = dest.bounds.y + r.y;
    let request = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        flags: WPF_ASYNCWINDOWPLACEMENT,
        showCmd: if target.state == State::Maximized {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOWNOACTIVATE
        }
        .0 as u32,
        ptMinPosition: POINT { x: -1, y: -1 },
        ptMaxPosition: POINT { x: -1, y: -1 },
        rcNormalPosition: RECT {
            left: x,
            top: y,
            right: x + r.w,
            bottom: y + r.h,
        },
    };
    unsafe {
        ensure!(
            !IsHungAppWindow(hwnd).as_bool(),
            "Window is not responding."
        );
        SetWindowPlacement(hwnd, &request)?;
    }
    Ok(())
}

fn property(set: HDEVINFO, info: &SP_DEVINFO_DATA, key: DEVPROPKEY) -> Option<String> {
    let mut value = [0u16; 1024];
    let mut kind = DEVPROPTYPE::default();
    unsafe {
        let buf = std::slice::from_raw_parts_mut(value.as_mut_ptr().cast(), size_of_val(&value));
        SetupDiGetDevicePropertyW(set, info, &key, &mut kind, Some(buf), None, 0).ok()?;
    }
    (kind == DEVPROP_TYPE_STRING && value[0] != 0).then(|| text(&value))
}

fn peripherals() -> Result<Vec<Peripheral>> {
    let mut found = vec![];
    unsafe {
        let set = Owned::new(SetupDiGetClassDevsW(
            None,
            PCWSTR::null(),
            None,
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        )?);
        for index in 0.. {
            let mut info = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if let Err(e) = SetupDiEnumDeviceInfo(*set, index, &mut info) {
                if e.code() == ERROR_NO_MORE_ITEMS.to_hresult() {
                    break;
                }
                return Err(e.into());
            }
            let Some(class) = property(*set, &info, DEVPKEY_Device_Class) else {
                continue;
            };
            if !matches!(
                class.to_ascii_lowercase().as_str(),
                "keyboard"
                    | "mouse"
                    | "hidclass"
                    | "camera"
                    | "image"
                    | "printer"
                    | "usb"
                    | "usbdevice"
                    | "ports"
                    | "bluetooth"
                    | "wpd"
            ) {
                continue;
            }
            let mut id = [0u16; 512];
            SetupDiGetDeviceInstanceIdW(*set, &info, Some(&mut id), None)?;
            let id = text(&id).to_uppercase();
            let name = property(*set, &info, DEVPKEY_Device_FriendlyName)
                .or_else(|| property(*set, &info, DEVPKEY_Device_DeviceDesc))
                .unwrap_or_else(|| id.clone());
            found.push(Peripheral { name, class, id });
        }
    }
    found.sort_by(|a, b| (&a.class, &a.name, &a.id).cmp(&(&b.class, &b.name, &b.id)));
    Ok(found)
}

fn endpoint_id(device: &IMMDevice) -> Result<String> {
    unsafe {
        let id: PWSTR = device.GetId()?;
        ensure!(!id.is_null(), "Windows returned an empty audio ID.");
        let value = id.to_string();
        CoTaskMemFree(Some(id.0.cast()));
        Ok(value?)
    }
}

fn endpoint_name(device: &IMMDevice) -> Result<String> {
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ)?;
        let mut value = store.GetValue(&PKEY_Device_FriendlyName)?;
        let mut name = [0; 1024];
        let result = PropVariantToString(&value, &mut name);
        PropVariantClear(&mut value)?;
        result?;
        Ok(text(&name))
    }
}

fn audio<T>(job: impl FnOnce(IMMDeviceEnumerator) -> Result<T>) -> Result<T> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let result = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(Into::into)
            .and_then(job);
        CoUninitialize();
        result
    }
}

fn percent(v: f32) -> u8 {
    (v.clamp(0., 1.) * 100.).round() as u8
}

fn endpoints(api: IMMDeviceEnumerator) -> Result<Vec<Endpoint>> {
    let mut result = vec![];
    unsafe {
        for direction in [eRender, eCapture] {
            let devices = api.EnumAudioEndpoints(direction, DEVICE_STATE_ACTIVE)?;
            let defaults = [
                (eConsole, "system"),
                (eMultimedia, "media"),
                (eCommunications, "calls"),
            ]
            .into_iter()
            .filter_map(|(role, label)| {
                let endpoint = api.GetDefaultAudioEndpoint(direction, role).ok()?;
                Some((endpoint_id(&endpoint).ok()?, label))
            })
            .collect::<Vec<_>>();
            for index in 0..devices.GetCount()? {
                let dev = devices.Item(index)?;
                let id = endpoint_id(&dev)?;
                let output = direction == eRender;
                let name = endpoint_name(&dev)
                    .ok()
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| id.clone());
                let roles = defaults
                    .iter()
                    .filter(|(device, _)| *device == id)
                    .map(|(_, role)| (*role).to_owned())
                    .collect();
                let volume = if output {
                    dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
                } else {
                    None
                };
                let level = volume
                    .as_ref()
                    .and_then(|v| v.GetMasterVolumeLevelScalar().ok())
                    .map(percent);
                let muted = volume
                    .as_ref()
                    .and_then(|v| v.GetMute().ok())
                    .map(BOOL::as_bool);
                result.push(Endpoint {
                    id,
                    name,
                    output,
                    roles,
                    level,
                    muted,
                });
            }
        }
    }
    Ok(result)
}

fn adjust(before: &Endpoint, value: u8) -> Result<()> {
    audio(|api| unsafe {
        let device = api.GetDevice(&HSTRING::from(&before.id))?;
        ensure!(
            before.output
                && value <= 100
                && device.GetState()? == DEVICE_STATE_ACTIVE
                && device.cast::<IMMEndpoint>()?.GetDataFlow()? == eRender
                && endpoint_id(&device)? == before.id,
            "Output no longer active."
        );
        let v: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        ensure!(
            Some(percent(v.GetMasterVolumeLevelScalar()?)) == before.level
                && Some(v.GetMute()?.as_bool()) == before.muted,
            "Sound settings changed."
        );
        v.SetMasterVolumeLevelScalar(f32::from(value) / 100., ptr::null())?;
        Ok(())
    })
}

pub struct Desktop;

impl Machine for Desktop {
    fn scan(&self) -> Result<Scan> {
        // This dedicated worker exits after the job. Never change the process DPI mode.
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let monitors = displays().context("Reading displays")?;
        let windows = windows(&monitors).context("Reading open windows")?;
        let mut warnings = vec![];
        let audio = audio(endpoints)
            .map_err(|e| warnings.push(format!("Audio unavailable: {e:#}")))
            .ok();
        let devices = peripherals()
            .map_err(|e| warnings.push(format!("Peripheral inventory unavailable: {e:#}")))
            .ok();
        let t = unsafe { GetLocalTime() };
        let time = format!(
            "{:04}-{:02}-{:02}  {:02}:{:02}:{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
        let desk = Desk {
            time,
            displays: monitors.into_iter().map(|(_, d)| d).collect(),
            windows,
            audio,
            devices,
        };
        desk.validate()?;
        Ok(Scan { desk, warnings })
    }

    fn apply(&self, operation: &Change, screens: &[Display]) -> Result<()> {
        match operation {
            Change::Place { before, target } => place(before, target, screens),
            Change::Level { before, value } => adjust(before, *value),
        }
    }

    fn settle(&self) {
        thread::sleep(Duration::from_millis(500));
    }
}
