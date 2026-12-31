use std::{
    io::{self, Read, Seek, SeekFrom},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

// DPAPI authenticates the entire ordered list for this Windows user. Use a
// separate purpose so other protected data cannot be imported as favorites.
pub(super) fn protect(bytes: &[u8], saving: bool) -> Result<Vec<u8>, String> {
    let blob = |data: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr().cast_mut(),
    };
    let input = blob(bytes);
    let purpose = blob(b"Orbit Quick launch v1");
    let mut result = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let ok = if saving {
            CryptProtectData(
                &input,
                null(),
                &purpose,
                null_mut(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                &purpose,
                null_mut(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        };
        if ok == 0 || result.pbData.is_null() {
            return Err("Windows could not protect or verify favorites for this account.".into());
        }
        let output = std::slice::from_raw_parts(result.pbData, result.cbData as usize).to_vec();
        LocalFree(result.pbData.cast());
        Ok(output)
    }
}

// PE32 and PE32+ put the subsystem at the same offset. A filename alone
// doesn't distinguish a desktop app from a script, DLL or console host.
fn desktop_image(file: &mut (impl Read + Seek)) -> io::Result<bool> {
    let mut dos = [0; 64];
    file.read_exact(&mut dos)?;
    let pe = u32::from_le_bytes(dos[60..64].try_into().unwrap());
    if &dos[..2] != b"MZ" || !(64..=1024 * 1024).contains(&pe) {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(u64::from(pe)))?;
    let mut header = [0; 94];
    file.read_exact(&mut header)?;
    let word = |i: usize| u16::from_le_bytes([header[i], header[i + 1]]);
    Ok(&header[..4] == b"PE\0\0"
        && word(20) >= 70
        && word(22) & 0x2002 == 0x0002
        && matches!(word(24), 0x10b | 0x20b)
        && word(92) == 2)
}

pub(super) fn fingerprint(file: &mut (impl Read + Seek)) -> Result<[u8; 32], String> {
    if !desktop_image(file).unwrap_or(false) {
        return Err(
            "Choose a Windows desktop application, not a console tool, script or DLL.".into(),
        );
    }
    file.rewind().map_err(|e| e.to_string())?;
    let failed = "Could not verify the application contents.";
    let mut hash = null_mut();
    if unsafe {
        BCryptCreateHash(
            BCRYPT_SHA256_ALG_HANDLE,
            &mut hash,
            null_mut(),
            0,
            null(),
            0,
            0,
        )
    } < 0
    {
        return Err(failed.into());
    }
    let result = (|| {
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let len = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if len == 0 {
                break;
            }
            if unsafe { BCryptHashData(hash, buffer.as_ptr(), len as u32, 0) } < 0 {
                return Err(failed.into());
            }
        }
        let mut digest = [0; 32];
        if unsafe { BCryptFinishHash(hash, digest.as_mut_ptr(), digest.len() as u32, 0) } < 0 {
            return Err(failed.into());
        }
        Ok(digest)
    })();
    unsafe { BCryptDestroyHash(hash) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn checks_gui_executable_headers_and_binds_the_whole_file() {
        let mut bytes = vec![0; 100_000];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60] = 64;
        bytes[64..68].copy_from_slice(b"PE\0\0");
        bytes[64 + 20] = 240;
        bytes[64 + 22] = 2;
        bytes[64 + 24..64 + 26].copy_from_slice(&0x20bu16.to_le_bytes());
        bytes[64 + 92] = 2;
        let original = fingerprint(&mut Cursor::new(&bytes)).unwrap();
        bytes[99_999] = 1;
        assert_ne!(fingerprint(&mut Cursor::new(&bytes)).unwrap(), original);
        bytes[64 + 92] = 3;
        assert!(fingerprint(&mut Cursor::new(&bytes)).is_err());
        bytes[64 + 92] = 2;
        bytes[64 + 23] = 0x20;
        assert!(fingerprint(&mut Cursor::new(&bytes)).is_err());
        assert!(fingerprint(&mut Cursor::new(b"not a PE")).is_err());
    }
}
