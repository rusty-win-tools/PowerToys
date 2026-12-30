use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, Prefix},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW,
    },
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
    },
    UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName},
};

pub fn permitted(attributes: u32) -> bool {
    attributes
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        == 0
}

pub fn valid_name(name: &OsStr) -> bool {
    let Some(s) = name.to_str() else { return false };
    if s.ends_with([' ', '.']) || s.contains(':') {
        return false;
    }
    let stem = s.split('.').next().unwrap_or_default().trim_end();
    if !matches!(stem.len(), 3..=7) {
        return true;
    }
    let upper = stem.to_ascii_uppercase();
    !matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        upper.strip_prefix(prefix).is_some_and(|s| {
            matches!(
                s,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

pub fn drive(path: &Path) -> io::Result<u8> {
    let mut parts = path.components();
    if let Some(Component::Prefix(prefix)) = parts.next()
        && let Prefix::Disk(letter) = prefix.kind()
        && parts.next() == Some(Component::RootDir)
        && parts.all(|part| matches!(part, Component::Normal(name) if valid_name(name)))
    {
        return Ok(letter);
    }
    Err(io::Error::other(
        "Choose a local drive path, not a share, device or relative path.",
    ))
}

// Keep the directories open without FILE_SHARE_DELETE while walking or reading.
// This also checks each ancestor, not just the last component of a picked path.
pub fn parents(path: &Path) -> io::Result<Vec<File>> {
    let letter = drive(path)?;
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    if !matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK
    ) {
        return Err(io::Error::other(
            "Network and unavailable drives are not indexed.",
        ));
    }
    let mut ancestors: Vec<_> = path.ancestors().skip(1).collect();
    ancestors.reverse();
    ancestors
        .into_iter()
        .map(|p| open(p, true, false))
        .collect()
}

pub fn open(path: &Path, directory: bool, content: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.custom_flags(
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
    );
    if content {
        options.read(true);
    } else {
        options
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
    }
    let file = options.open(path)?;
    let info = file.metadata()?;
    if !permitted(info.file_attributes())
        || (if directory {
            !info.is_dir()
        } else {
            !info.is_file()
        })
    {
        return Err(io::Error::other(if directory {
            "Not a local folder, or a link or offline placeholder."
        } else {
            "Not a regular local file, or a link or offline placeholder."
        }));
    }
    Ok(file)
}

pub fn reveal(path: &Path, directory: bool) -> io::Result<()> {
    let _parents = parents(path)?;
    let _handle = open(path, directory, false)?;
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // Select an absolute item in its containing folder. No command line, verb
    // or file association is involved, even for files with executable names.
    unsafe {
        let hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        if hr < 0 {
            return Err(io::Error::other(format!("Shell unavailable (0x{hr:08X}).")));
        }
        let mut id = null_mut();
        let mut hr = SHParseDisplayName(wide.as_ptr(), null_mut(), &mut id, 0, null_mut());
        if hr >= 0 && !id.is_null() {
            hr = SHOpenFolderAndSelectItems(id, 0, null(), 0);
        }
        CoTaskMemFree(id.cast());
        CoUninitialize();
        if hr < 0 || id.is_null() {
            Err(io::Error::other(format!(
                "Explorer could not select this item (0x{hr:08X})."
            )))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_non_drive_and_ambiguous_paths_before_io() {
        for name in [
            r"\\host\share\test",
            r"\\?\UNC\host\share\file",
            r"\\.\pipe\name",
            r"D:relative",
            r"C:\root\..\child",
            r"C:\root\file:stream",
            r"C:\root\Nul.txt",
            r"C:\root\aux.",
        ] {
            assert!(drive(Path::new(name)).is_err(), "{name}");
        }
        assert!(drive(Path::new(r"F:\Documents\report 1.txt")).is_ok());
        assert!(!permitted(
            FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE
        ));
    }
}
