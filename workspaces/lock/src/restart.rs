use std::{
    io,
    os::windows::{ffi::OsStrExt, io::FromRawHandle, io::OwnedHandle},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS, FILETIME},
    System::{RestartManager::*, Threading::*},
};

struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { RmEndSession(self.0) };
    }
}

fn check(status: u32) -> io::Result<()> {
    match status {
        ERROR_SUCCESS => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

pub fn query(paths: &[PathBuf]) -> io::Result<Vec<RM_PROCESS_INFO>> {
    let mut handle = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    check(unsafe { RmStartSession(&mut handle, 0, key.as_mut_ptr()) })?;
    let session = Session(handle);
    let names: Vec<Vec<u16>> = paths
        .iter()
        .map(|p| p.as_os_str().encode_wide().chain([0]).collect())
        .collect();
    let pointers: Vec<_> = names.iter().map(|name| name.as_ptr()).collect();
    check(unsafe {
        RmRegisterResources(
            session.0,
            pointers.len() as u32,
            pointers.as_ptr(),
            0,
            null(),
            0,
            null(),
        )
    })?;

    // The list can grow between sizing and retrieval, even in the same session.
    let mut list = Vec::new();
    for _ in 0..5 {
        let mut count = list.len() as u32;
        let mut needed = 0;
        let mut reasons = 0;
        let buffer = if list.is_empty() {
            null_mut()
        } else {
            list.as_mut_ptr()
        };
        let status = unsafe { RmGetList(session.0, &mut needed, &mut count, buffer, &mut reasons) };
        if status == ERROR_MORE_DATA {
            list.resize(needed as usize, RM_PROCESS_INFO::default());
            continue;
        }
        check(status)?;
        list.truncate(count as usize);
        return Ok(list);
    }
    Err(io::Error::other(
        "The process list kept changing. Try refreshing.",
    ))
}

fn timestamp(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Id {
    pub pid: u32,
    started: u64,
}

impl From<RM_UNIQUE_PROCESS> for Id {
    fn from(process: RM_UNIQUE_PROCESS) -> Self {
        Self {
            pid: process.dwProcessId,
            started: timestamp(process.ProcessStartTime),
        }
    }
}

fn image_path(id: Id) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id.pid) };
    if handle.is_null() {
        return None;
    }
    let _owned = unsafe { OwnedHandle::from_raw_handle(handle) };
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    let ok = unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) };
    // A PID may already have been recycled since Restart Manager took its snapshot.
    if ok == 0 || timestamp(created) != id.started {
        return None;
    }
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| String::from_utf16_lossy(&path[..len as usize]))
}

fn string(value: &[u16]) -> String {
    let end = value.iter().position(|&c| c == 0).unwrap_or(value.len());
    String::from_utf16_lossy(&value[..end])
}

pub struct Process {
    pub name: String,
    pub image: Option<String>,
    pub kind: &'static str,
    pub advice: &'static str,
    pub services: Vec<String>,
}

impl Process {
    #[allow(non_upper_case_globals)]
    pub fn new(info: &RM_PROCESS_INFO) -> Self {
        let id = Id::from(info.Process);
        let image = image_path(id);
        let mut name = string(&info.strAppName);
        if name.is_empty() {
            name = image
                .as_deref()
                .and_then(|s| Path::new(s).file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("Process {}", id.pid));
        }
        let (kind, advice) = match info.ApplicationType {
            RmExplorer => (
                "File Explorer",
                "Close preview panes and Explorer windows showing this file, then refresh.",
            ),
            RmService => (
                "Service",
                "Let the service finish. Ask its administrator for help if it stays busy.",
            ),
            RmCritical => (
                "System process",
                "Leave this process running. Save your work and ask an administrator for help.",
            ),
            RmConsole => (
                "Console",
                "Let the command finish or exit it normally, then refresh.",
            ),
            _ => (
                "Application",
                "Save your work and close the document or app normally, then refresh.",
            ),
        };
        Self {
            name,
            image,
            kind,
            advice,
            services: Vec::new(),
        }
    }

    pub fn add_service(&mut self, info: &RM_PROCESS_INFO) {
        let service = string(&info.strServiceShortName);
        if !service.is_empty() && !self.services.contains(&service) {
            self.services.push(service);
        }
    }
}
