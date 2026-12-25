use super::{account, entry, Error, SecretStore};
use std::path::Path;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Credentials::CRED_MAX_CREDENTIAL_BLOB_SIZE;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject, INFINITE};

const PART_BYTES: usize = CRED_MAX_CREDENTIAL_BLOB_SIZE as usize;
const HEADS: [&[u8]; 2] = [b"\0ox-keyring-a", b"\0ox-keyring-b"];

struct Lock(HANDLE);

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

fn lock(id: &str) -> Result<Lock, Error> {
    let name: Vec<u16> = format!("Global\\Monolex.OX.keyring.{id}\0").encode_utf16().collect();
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    match unsafe { WaitForSingleObject(handle, INFINITE) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Lock(handle)),
        _ => {
            let error = std::io::Error::last_os_error();
            unsafe { CloseHandle(handle); }
            Err(error.into())
        }
    }
}

fn incomplete() -> Error {
    Error::Custody("Windows Credential Manager could not read the complete stored credential".into())
}

fn clear(bank: &str) -> Result<(), Error> {
    let mut count = 0usize;
    while entry(&format!("{bank}.{count}"))?.read()?.is_some() {
        count += 1;
    }
    for index in (0..count).rev() {
        entry(&format!("{bank}.{index}"))?.delete()?;
    }
    Ok(())
}

pub(crate) fn read(root: &Path) -> Result<Option<Vec<u8>>, Error> {
    let id = account(root);
    let _lock = lock(&id)?;
    let Some(raw) = entry(&id)?.read()? else { return Ok(None) };
    let Some(slot) = HEADS.iter().position(|head| *head == raw.as_slice()) else {
        return Ok(Some(raw));
    };
    let bank = format!("{id}.parts.{slot}");
    let mut value = Vec::new();
    let mut index = 0usize;
    loop {
        let part = entry(&format!("{bank}.{index}"))?.read()?.ok_or_else(incomplete)?;
        let (last, bytes) = part.split_first().ok_or_else(incomplete)?;
        value.extend_from_slice(bytes);
        if *last == 1 {
            return Ok(Some(value));
        }
        index += 1;
    }
}

pub(crate) fn replace(root: &Path, updated: Option<&[u8]>) -> Result<(), Error> {
    let id = account(root);
    let _lock = lock(&id)?;
    let primary = entry(&id)?;
    match updated {
        Some(value) if value.len() > PART_BYTES => {
            let next = usize::from(primary.read()?.as_deref() == Some(HEADS[0]));
            let bank = format!("{id}.parts.{next}");
            clear(&bank)?;
            let mut parts = value.chunks(PART_BYTES - 1).enumerate().peekable();
            while let Some((index, bytes)) = parts.next() {
                let mut part = Vec::with_capacity(1 + bytes.len());
                part.push(u8::from(parts.peek().is_none()));
                part.extend_from_slice(bytes);
                if let Err(error) = entry(&format!("{bank}.{index}")).and_then(|record| record.write(&part)) {
                    let _ = clear(&bank);
                    return Err(error);
                }
            }
            primary.write(HEADS[next])?;
            return clear(&format!("{id}.parts.{}", 1 - next));
        }
        Some(value) => primary.write(value)?,
        None => primary.delete()?,
    }
    clear(&format!("{id}.parts.0"))?;
    clear(&format!("{id}.parts.1"))
}
