use crate::session::{Host, Power, Process, Request, Requirement};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_NO_MORE_FILES, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Power::{
            GetSystemPowerStatus, PowerClearRequest, PowerCreateRequest,
            PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest,
            SYSTEM_POWER_STATUS,
        },
        RemoteDesktop::ProcessIdToSessionId,
        SystemServices::POWER_REQUEST_CONTEXT_VERSION,
        Threading::{
            GetProcessTimes, OpenProcess, POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, REASON_CONTEXT,
            REASON_CONTEXT_0, WaitForSingleObject,
        },
    },
};

pub struct Windows;
pub struct PowerRequest(OwnedHandle);

// Only new, non-inherited kernel handles are passed here. CloseHandle runs on every exit.
unsafe fn own(raw: HANDLE) -> io::Result<OwnedHandle> {
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
    }
}

impl Request for PowerRequest {
    fn set(&mut self, what: Requirement, enable: bool) -> Result<(), String> {
        let kind = match what {
            Requirement::System => PowerRequestSystemRequired,
            Requirement::Display => PowerRequestDisplayRequired,
        };
        let ok = unsafe {
            if enable {
                PowerSetRequest(self.0.as_raw_handle(), kind)
            } else {
                PowerClearRequest(self.0.as_raw_handle(), kind)
            }
        };
        if ok == 0 {
            let action = if enable { "set" } else { "clear" };
            return Err(format!(
                "Windows couldn't {action} the {what:?} request: {}",
                io::Error::last_os_error()
            ));
        }
        Ok(())
    }
}

impl Host for Windows {
    type Request = PowerRequest;
    type Watch = OwnedHandle;

    fn create(&self) -> Result<PowerRequest, String> {
        let mut reason: Vec<u16> = "Rusty Awake: user-requested keep-awake session\0"
            .encode_utf16()
            .collect();
        let context = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: reason.as_mut_ptr(),
            },
        };
        unsafe { own(PowerCreateRequest(&context)) }
            .map(PowerRequest)
            .map_err(|e| format!("Windows could not create a power request: {e}"))
    }

    fn watch(&self, process: &Process) -> Result<OwnedHandle, String> {
        let (handle, created) = open(process.pid).map_err(|e| {
            format!(
                "Choose a running app again. Can't watch {}: {e}",
                process.name
            )
        })?;
        if process.created != created {
            return Err("That process has restarted. Choose a running app again.".into());
        }
        Ok(handle)
    }

    fn running(&self, process: &OwnedHandle) -> Result<bool, String> {
        match unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } {
            WAIT_TIMEOUT => Ok(true),
            WAIT_OBJECT_0 => Ok(false),
            _ => Err(io::Error::last_os_error().to_string()),
        }
    }
}

pub fn power() -> Power {
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return Power::default();
    }
    Power {
        plugged: match status.ACLineStatus {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        },
        percent: (status.BatteryFlag != 128 && status.BatteryLifePercent <= 100)
            .then_some(status.BatteryLifePercent),
    }
}

fn open(pid: u32) -> io::Result<(OwnedHandle, u64)> {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let process = unsafe { own(OpenProcess(rights, 0, pid))? };
    let mut times = [FILETIME::default(); 4];
    let [created, ended, kernel, user] = &mut times;
    if unsafe { GetProcessTimes(process.as_raw_handle(), created, ended, kernel, user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let stamp = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    Ok((process, stamp))
}

fn session(pid: u32) -> io::Result<u32> {
    let mut id = 0;
    if unsafe { ProcessIdToSessionId(pid, &mut id) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(id)
}

pub fn processes() -> io::Result<Vec<Process>> {
    let own_pid = std::process::id();
    let own_session = session(own_pid)?;
    let snapshot = unsafe { own(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0))? };
    let mut info = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut apps = Vec::new();
    let mut ok = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut info) };
    while ok != 0 {
        let pid = info.th32ProcessID;
        if pid != own_pid
            && session(pid).ok() == Some(own_session)
            && let Ok((handle, created)) = open(pid)
            && Windows.running(&handle) == Ok(true)
        {
            let end = info
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szExeFile.len());
            apps.push(Process {
                name: String::from_utf16_lossy(&info.szExeFile[..end]),
                pid,
                created,
            });
        }
        ok = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut info) };
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
        return Err(error);
    }
    apps.sort_by_cached_key(|p| (p.name.to_lowercase(), p.pid));
    Ok(apps)
}
