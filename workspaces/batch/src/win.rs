use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io,
    mem::{offset_of, size_of},
    os::windows::{ffi::OsStrExt, fs::MetadataExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::*;

pub fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && !name.ends_with(['.', ' '])
            && name.encode_utf16().count() <= 255
            && !name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c)),
        "Invalid Windows name: {name:?}"
    );
    let base = name
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    let numbered = base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"));
    ensure!(
        !matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
        ) && !numbered.is_some_and(
            |n| n.len() == 1 && "123456789".contains(n) || matches!(n, "¹" | "²" | "³")
        ),
        "Reserved Windows name: {name}"
    );
    Ok(())
}

pub fn check_path(path: &Path) -> Result<()> {
    let mut parts = path.components();
    ensure!(
        matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            && parts.next() == Some(Component::RootDir),
        "Use an absolute drive path, not a device or network path"
    );
    ensure!(
        path.as_os_str().encode_wide().count() < 260,
        "Path exceeds 259 characters"
    );
    for part in parts {
        ensure!(
            matches!(part, Component::Normal(_)),
            "Invalid path component"
        );
        check_name(part.as_os_str().to_str().context("Non-Unicode filename")?)?;
    }
    Ok(())
}

pub fn regular(meta: &fs::Metadata) -> Result<()> {
    ensure!(
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Links and reparse points are not supported"
    );
    Ok(())
}

/// Check every ancestor and keep it open without delete sharing during a change.
pub fn directories(path: &Path, create: bool) -> Result<Vec<File>> {
    check_path(path)?;
    let mut locks = Vec::new();
    for dir in path
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .skip(1)
    {
        if create && !dir.try_exists()? {
            fs::create_dir(dir).with_context(|| format!("Create {}", dir.display()))?;
        }
        let handle = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(dir)
            .with_context(|| format!("Open folder {}", dir.display()))?;
        let meta = handle.metadata()?;
        regular(&meta)?;
        ensure!(meta.is_dir(), "{} is not a folder", dir.display());
        locks.push(handle);
    }
    Ok(locks)
}

pub fn open(path: &Path, changing: bool) -> Result<File> {
    check_path(path)?;
    let file = OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | if changing { DELETE } else { 0 })
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .with_context(|| format!("Open {}", path.display()))?;
    let metadata = file.metadata()?;
    regular(&metadata)?;
    ensure!(metadata.is_file(), "Only regular files are supported");
    Ok(file)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Stamp {
    volume: u32,
    id: u64,
    pub size: u64,
    modified: u64,
    created: u64,
}

pub fn stamp(file: &File) -> Result<Stamp> {
    let mut data = BY_HANDLE_FILE_INFORMATION::default();
    // The file owns a valid Windows handle throughout the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut data) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let pair = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
    Ok(Stamp {
        volume: data.dwVolumeSerialNumber,
        id: pair(data.nFileIndexHigh, data.nFileIndexLow),
        size: pair(data.nFileSizeHigh, data.nFileSizeLow),
        modified: pair(
            data.ftLastWriteTime.dwHighDateTime,
            data.ftLastWriteTime.dwLowDateTime,
        ),
        created: pair(
            data.ftCreationTime.dwHighDateTime,
            data.ftCreationTime.dwLowDateTime,
        ),
    })
}

pub fn move_locked(file: &File, dest: &Path) -> Result<()> {
    check_path(dest)?;
    let wide: Vec<_> = dest.as_os_str().encode_wide().collect();
    let bytes = wide.len() * size_of::<u16>();
    let size = size_of::<FILE_RENAME_INFO>() + bytes;
    // This variable-length struct must be pointer-aligned. Zeroing leaves
    // ReplaceIfExists = FALSE, a null RootDirectory and a trailing UTF-16 NUL.
    let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
    let ptr = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    let ok = unsafe {
        (*ptr).FileNameLength = bytes as u32;
        let name = ptr
            .cast::<u8>()
            .add(offset_of!(FILE_RENAME_INFO, FileName))
            .cast::<u16>();
        name.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            ptr.cast(),
            size as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error()).context("Cannot move without replacing a file");
    }
    Ok(())
}

pub fn delete_locked(file: &File) -> Result<()> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // Delete the verified handle, never an independently resolved filename.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error()).context("Could not remove the generated copy");
    }
    Ok(())
}
