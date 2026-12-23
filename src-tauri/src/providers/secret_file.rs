//! One secret on the disk. Windows encrypts it for the person who is signed in to this computer: nobody else can open it.
//! Not every Linux has a store of keys, so there the secret lies as it is, in a file that only its owner may open.

use super::replace_file;
use std::path::Path;

pub(super) fn write(path: &Path, secret: &[u8]) -> Result<(), String> {
    replace_file(path, &protect(secret)?).map_err(|_| "Не удалось сохранить вход на диске".into())
}
/// `None`: there is no file.
pub(super) fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => unprotect(bytes).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Не удалось прочитать сохранённый вход".into()),
    }
}

#[cfg(windows)]
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

#[cfg(windows)]
fn protect(secret: &[u8]) -> Result<Vec<u8>, String> {
    let mut sealed = CRYPT_INTEGER_BLOB::default();
    // The call only reads `secret`, and what it gives back is freed in `take`.
    unsafe { CryptProtectData(&blob(secret)?, windows::core::PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut sealed) }
        .map_err(|_| "Windows не зашифровала вход")?;
    Ok(take(sealed))
}
#[cfg(windows)]
fn unprotect(sealed: Vec<u8>) -> Result<Vec<u8>, String> {
    let mut secret = CRYPT_INTEGER_BLOB::default();
    // The call only reads `sealed`, and what it gives back is freed in `take`.
    unsafe { CryptUnprotectData(&blob(&sealed)?, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut secret) }
        .map_err(|_| "Windows не расшифровала сохранённый вход")?;
    Ok(take(secret))
}
#[cfg(windows)]
fn blob(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB, String> {
    let length = u32::try_from(bytes.len()).map_err(|_| "Сохранённый вход слишком большой")?;
    Ok(CRYPT_INTEGER_BLOB { cbData: length, pbData: bytes.as_ptr().cast_mut() })
}
/// The bytes that Windows gave, copied. Their own place is given back to it.
#[cfg(windows)]
fn take(given: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    if given.pbData.is_null() {
        return Vec::new();
    }
    // Windows filled `cbData` bytes at `pbData`, and nobody else frees them.
    unsafe {
        let bytes = std::slice::from_raw_parts(given.pbData, given.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(given.pbData.cast())));
        bytes
    }
}

#[cfg(not(windows))]
fn protect(secret: &[u8]) -> Result<Vec<u8>, String> {
    Ok(secret.to_vec())
}
#[cfg(not(windows))]
fn unprotect(secret: Vec<u8>) -> Result<Vec<u8>, String> {
    Ok(secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_comes_back_and_is_not_readable_in_the_file() {
        let folder = std::env::temp_dir().join(format!("wwt-secret-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("login.dat");
        assert_eq!(read(&file), Ok(None), "файла ещё нет");
        write(&file, b"REFRESH-SECRET").unwrap();
        assert_eq!(read(&file).unwrap().as_deref(), Some(&b"REFRESH-SECRET"[..]));
        #[cfg(windows)]
        assert!(!std::fs::read(&file).unwrap().windows(14).any(|part| part == b"REFRESH-SECRET"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        write(&file, b"second").unwrap();
        assert_eq!(read(&file).unwrap().as_deref(), Some(&b"second"[..]));
        let names: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names, ["login.dat"], "временных файлов не осталось");
        // A folder stands in the place of the file: the write fails and leaves nothing beside.
        let taken = folder.join("taken");
        std::fs::create_dir_all(taken.join("inside")).unwrap();
        assert!(write(&taken, b"third").is_err());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2, "временных файлов не осталось");
        // Not a file of this person on this computer.
        #[cfg(windows)]
        {
            std::fs::write(&file, b"broken").unwrap();
            assert!(read(&file).is_err());
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
