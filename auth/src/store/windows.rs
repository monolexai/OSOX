use crate::error::Error;
use std::ffi::c_void;
use std::fs;
use std::io;
use std::mem::{offset_of, size_of};
use std::ops::{Deref, DerefMut};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, PathBuf};
use std::ptr;
use windows_sys::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_FILE_NOT_FOUND,
    ERROR_INSUFFICIENT_BUFFER, ERROR_PATH_NOT_FOUND, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    CopySid, CreateWellKnownSid, GetLengthSid,
    GetTokenInformation,
    IsValidSid, IsWellKnownSid,
    PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser, WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, CreateFileW,
    SetFileInformationByHandle, CREATE_NEW, DELETE,
    FILE_ATTRIBUTE_NORMAL,
    FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
    FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
    FileDispositionInfo,
    FileRenameInfo, FileRenameInfoEx, OPEN_EXISTING, READ_CONTROL, SYNCHRONIZE,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const RENAME_REPLACE_IF_EXISTS: u32 = 1;
const RENAME_POSIX_SEMANTICS: u32 = 2;
const MAX_SID_BYTES: usize = 68;
const MAX_TOKEN_USER_BYTES: usize = 64 * 1024;
const MAX_WINDOWS_PATH_UNITS: usize = 32_760;

#[derive(Clone, Copy)]
pub(super) enum EntryAccess {
    Read,
    ReadWrite,
    ReadDelete,
}

impl EntryAccess {
    fn desired_access(self) -> u32 {
        match self {
            Self::Read => windows_sys::Win32::Foundation::GENERIC_READ | READ_CONTROL,
            Self::ReadWrite => {
                windows_sys::Win32::Foundation::GENERIC_READ
                    | windows_sys::Win32::Foundation::GENERIC_WRITE
                    | READ_CONTROL
                    | SYNCHRONIZE
            }
            Self::ReadDelete => {
                windows_sys::Win32::Foundation::GENERIC_READ
                    | READ_CONTROL
                    | DELETE
                    | SYNCHRONIZE
            }
        }
    }
}

pub(super) struct SecureAuthDir {
    path: PathBuf,
    directory: fs::File,
    ancestors: Vec<fs::File>,
    user_sid: Sid,
}

impl SecureAuthDir {
    pub(super) fn open(path: &Path, create: bool) -> Result<Option<Self>, Error> {
        let path = &normalized_path(path)?;
        let user_sid = current_user_sid()?;
        let mut cursor = PathBuf::new();
        let mut handles = Vec::new();
        let mut saw_prefix = false;
        let mut saw_root = false;
        let mut saw_name = false;

        for component in path.components() {
            match component {
                Component::Prefix(prefix) if !saw_prefix && cursor.as_os_str().is_empty() => {
                    cursor.push(prefix.as_os_str());
                    saw_prefix = true;
                }
                Component::RootDir if saw_prefix && !saw_root => {
                    cursor.push(component.as_os_str());
                    saw_root = true;
                    handles.push(open_directory_path(&cursor)?);
                }
                Component::Normal(name) if saw_root => {
                    saw_name = true;
                    cursor.push(name);
                    let directory = match open_directory_path(&cursor) {
                        Ok(directory) => directory,
                        Err(error) if is_missing(&error) && create => {
                            match create_private_directory(&cursor, &user_sid) {
                                Ok(()) => {}
                                Err(create_error) if is_already_exists(&create_error) => {}
                                Err(create_error) => return Err(create_error.into()),
                            }
                            open_directory_path(&cursor)?
                        }
                        Err(error) if is_missing(&error) => return Ok(None),
                        Err(error) => return Err(error.into()),
                    };
                    handles.push(directory);
                }
                _ => {
                    return Err(Error::Custody(
                        "auth directory must be an absolute normalized Windows path".into(),
                    ));
                }
            }
        }

        if !saw_prefix || !saw_root || !saw_name {
            return Err(Error::Custody(
                "auth directory must name a directory below a Windows volume root".into(),
            ));
        }
        let directory = handles.pop().ok_or_else(|| {
            Error::Custody("auth directory did not yield an opened directory handle".into())
        })?;
        Ok(Some(Self {
            path: path.to_path_buf(),
            directory,
            ancestors: handles,
            user_sid,
        }))
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn try_clone(&self) -> Result<Self, Error> {
        let mut ancestors = Vec::with_capacity(self.ancestors.len());
        for ancestor in &self.ancestors {
            ancestors.push(ancestor.try_clone()?);
        }
        Ok(Self {
            path: self.path.clone(),
            directory: self.directory.try_clone()?,
            ancestors,
            user_sid: self.user_sid.clone(),
        })
    }

    pub(super) fn open_existing(
        &self,
        name: &str,
        access: EntryAccess,
    ) -> Result<Option<fs::File>, Error> {
        let path = self.path.join(name);
        let file = match open_file_path(&path, access.desired_access(), true) {
            Ok(file) => file,
            Err(error) if is_missing(&error) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        Ok(Some(file))
    }

    pub(super) fn open_lock(&self, name: &str) -> Result<fs::File, Error> {
        let path = self.path.join(name);
        let descriptor =
            SecurityDescriptor::private(&self.user_sid, ObjectKind::File)?;
        let attributes = descriptor.attributes();
        let desired = windows_sys::Win32::Foundation::GENERIC_READ
            | windows_sys::Win32::Foundation::GENERIC_WRITE
            | READ_CONTROL
            | SYNCHRONIZE;
        let (file, created) = match create_file_path(
            &path,
            desired,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            Some(&attributes),
        ) {
            Ok(file) => (file, true),
            Err(error) if is_already_exists(&error) => (
                open_file_path_with_shares(
                    &path,
                    desired,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                )?,
                false,
            ),
            Err(error) => return Err(error.into()),
        };
        if created {
            file.sync_all()?;
        }
        Ok(file)
    }

    pub(super) fn create_temp(&self, name: &str) -> Result<TempEntry, Error> {
        let path = self.path.join(name);
        let descriptor = SecurityDescriptor::private(
            &self.user_sid,
            ObjectKind::File,
        )?;
        let attributes = descriptor.attributes();
        let desired = windows_sys::Win32::Foundation::GENERIC_READ
            | windows_sys::Win32::Foundation::GENERIC_WRITE
            | READ_CONTROL
            | DELETE
            | SYNCHRONIZE;
        let file = create_file_path(
            &path,
            desired,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            Some(&attributes),
        )?;
        Ok(TempEntry {
            file,
            armed: true,
        })
    }

    pub(super) fn atomic_install(
        &self,
        temporary: &mut TempEntry,
        name: &str,
    ) -> Result<(), Error> {
        let target = wide_path(&self.path.join(name))?;
        let name_bytes = (target.len() - 1)
            .checked_mul(size_of::<u16>())
            .and_then(|length| u32::try_from(length).ok())
            .ok_or_else(|| Error::Limited("auth store entry name is too long".into()))?;
        let name_offset = offset_of!(FILE_RENAME_INFO, FileName);
        let total = name_offset
            .checked_add(target.len() * size_of::<u16>())
            .ok_or_else(|| Error::Limited("auth rename record is too large".into()))?;
        let word = size_of::<usize>();
        let words = total
            .checked_add(word - 1)
            .map(|length| length / word)
            .ok_or_else(|| Error::Limited("auth rename record is too large".into()))?;
        let mut buffer = vec![0usize; words];
        let rename = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        unsafe {
            (*rename).Anonymous.Flags = RENAME_REPLACE_IF_EXISTS | RENAME_POSIX_SEMANTICS;
            (*rename).RootDirectory = ptr::null_mut();
            (*rename).FileNameLength = name_bytes;
            ptr::copy_nonoverlapping(
                target.as_ptr(),
                buffer
                    .as_mut_ptr()
                    .cast::<u8>()
                    .add(name_offset)
                    .cast::<u16>(),
                target.len(),
            );
        }
        let total = u32::try_from(total)
            .map_err(|_| Error::Limited("auth rename record is too large".into()))?;
        let handle = raw_handle(&temporary.file);
        let mut renamed = unsafe {
            SetFileInformationByHandle(handle, FileRenameInfoEx, rename.cast::<c_void>(), total)
        };
        if renamed == 0 {
            unsafe {
                (*rename).Anonymous.Flags = 0;
                (*rename).Anonymous.ReplaceIfExists = true;
            }
            renamed = unsafe {
                SetFileInformationByHandle(handle, FileRenameInfo, rename.cast::<c_void>(), total)
            };
        }
        if renamed == 0 {
            return Err(io::Error::last_os_error().into());
        }

        temporary.armed = false;
        Ok(())
    }

    pub(super) fn remove_file(&self, file: &fs::File) -> Result<(), Error> {
        disposition_delete(file)
    }

    pub(super) fn remove_existing(&self, name: &str) -> Result<bool, Error> {
        let Some(file) = self.open_existing(name, EntryAccess::ReadDelete)? else {
            return Ok(false);
        };
        self.remove_file(&file)?;
        drop(file);
        Ok(true)
    }
}

pub(super) struct TempEntry {
    file: fs::File,
    armed: bool,
}

impl TempEntry {
    pub(super) fn file(&self) -> &fs::File {
        &self.file
    }

    pub(super) fn file_mut(&mut self) -> &mut fs::File {
        &mut self.file
    }
}

impl Deref for TempEntry {
    type Target = fs::File;

    fn deref(&self) -> &Self::Target {
        &self.file
    }
}

impl DerefMut for TempEntry {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.file
    }
}

impl Drop for TempEntry {
    fn drop(&mut self) {
        if self.armed {
            let _ = disposition_delete(&self.file);
        }
    }
}

#[derive(Clone)]
struct Sid {
    storage: Vec<usize>,
}

impl Sid {
    fn copy_from(source: PSID) -> Result<Self, Error> {
        if source.is_null() || unsafe { IsValidSid(source) } == 0 {
            return Err(Error::Custody("Windows returned an invalid user SID".into()));
        }
        let length = unsafe { GetLengthSid(source) } as usize;
        if length == 0 || length > MAX_SID_BYTES {
            return Err(Error::Custody(
                "Windows returned an invalid user SID length".into(),
            ));
        }
        let word = size_of::<usize>();
        let mut storage = vec![0usize; (length + word - 1) / word];
        if unsafe { CopySid(length as u32, storage.as_mut_ptr().cast(), source) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self { storage })
    }

    fn as_ptr(&self) -> PSID {
        self.storage.as_ptr().cast_mut().cast()
    }

    fn is_local_system(&self) -> bool {
        (unsafe { IsWellKnownSid(self.as_ptr(), WinLocalSystemSid) }) != 0
    }

    fn sddl(&self) -> Result<String, Error> {
        let mut value = ptr::null_mut();
        if unsafe { ConvertSidToStringSidW(self.as_ptr(), &mut value) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let allocation = LocalAllocation(value.cast());
        let mut length = 0usize;
        while length <= 256 {
            if unsafe { *value.add(length) } == 0 {
                let text =
                    String::from_utf16(unsafe { std::slice::from_raw_parts(value, length) })
                        .map_err(|_| {
                            Error::Custody("Windows returned a malformed SID string".into())
                        })?;
                drop(allocation);
                return Ok(text);
            }
            length += 1;
        }
        Err(Error::Custody(
            "Windows returned an overlong SID string".into(),
        ))
    }
}

#[derive(Clone, Copy)]
enum ObjectKind {
    Directory,
    File,
}

struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

impl SecurityDescriptor {
    fn private(user_sid: &Sid, kind: ObjectKind) -> Result<Self, Error> {
        let sid = user_sid.sddl()?;
        let flags = match kind {
            ObjectKind::Directory => "OICI",
            ObjectKind::File => "",
        };
        let sddl = if user_sid.is_local_system() {
            format!("O:{sid}D:P(A;{flags};FA;;;SY)")
        } else {
            format!("O:{sid}D:P(A;{flags};FA;;;{sid})(A;{flags};FA;;;SY)")
        };
        Self::from_sddl(&sddl)
    }

    fn from_sddl(sddl: &str) -> Result<Self, Error> {
        let wide = wide_string(sddl)?;
        let mut descriptor = ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        if descriptor.is_null() {
            return Err(Error::Custody(
                "Windows returned a null security descriptor".into(),
            ));
        }
        Ok(Self(descriptor))
    }

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0,
            bInheritHandle: 0,
        }
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0.cast()) };
    }
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

struct KernelHandle(HANDLE);

impl Drop for KernelHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

fn current_user_sid() -> Result<Sid, Error> {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let token = KernelHandle(token);
    let mut required = 0u32;
    let first =
        unsafe { GetTokenInformation(token.0, TokenUser, ptr::null_mut(), 0, &mut required) };
    if first != 0 {
        return Err(Error::Custody(
            "Windows accepted an empty TOKEN_USER buffer unexpectedly".into(),
        ));
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
        || required < size_of::<TOKEN_USER>() as u32
        || required as usize > MAX_TOKEN_USER_BYTES
    {
        return Err(error.into());
    }
    let word = size_of::<usize>();
    let mut buffer = vec![0usize; (required as usize + word - 1) / word];
    let mut received = required;
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            required,
            &mut received,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    if received > required || received < size_of::<TOKEN_USER>() as u32 {
        return Err(Error::Custody(
            "Windows returned a malformed TOKEN_USER record".into(),
        ));
    }
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    Sid::copy_from(user.User.Sid)
}

fn normalized_path(path: &Path) -> Result<PathBuf, Error> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| Error::Custody(format!("current folder unavailable: {error}")))?
            .join(path)
    };
    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            other => normal.push(other.as_os_str()),
        }
    }
    Ok(normal)
}

fn wide_string(value: &str) -> Result<Vec<u16>, Error> {
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    if wide.iter().any(|unit| *unit == 0) {
        return Err(Error::Custody("Windows string contains a NUL unit".into()));
    }
    wide.push(0);
    Ok(wide)
}

fn wide_path(path: &Path) -> Result<Vec<u16>, Error> {
    let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    if raw.len() > MAX_WINDOWS_PATH_UNITS {
        return Err(Error::Limited("Windows path is too long".into()));
    }
    let mut wide = if raw.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16])
        || raw.starts_with(&[b'\\' as u16, b'\\' as u16, b'.' as u16, b'\\' as u16])
    {
        raw
    } else if raw.starts_with(&[b'\\' as u16, b'\\' as u16]) {
        let mut extended = Vec::with_capacity(raw.len() + 7);
        extended.extend_from_slice(&[
            b'\\' as u16,
            b'\\' as u16,
            b'?' as u16,
            b'\\' as u16,
            b'U' as u16,
            b'N' as u16,
            b'C' as u16,
            b'\\' as u16,
        ]);
        extended.extend_from_slice(&raw[2..]);
        extended
    } else {
        let mut extended = Vec::with_capacity(raw.len() + 5);
        extended.extend_from_slice(&[
            b'\\' as u16,
            b'\\' as u16,
            b'?' as u16,
            b'\\' as u16,
        ]);
        extended.extend_from_slice(&raw);
        extended
    };
    if wide.iter().any(|unit| *unit == 0) {
        return Err(Error::Custody("Windows path contains a NUL unit".into()));
    }
    wide.push(0);
    Ok(wide)
}

fn create_private_directory(path: &Path, user_sid: &Sid) -> Result<(), io::Error> {
    let descriptor =
        SecurityDescriptor::private(user_sid, ObjectKind::Directory).map_err(error_to_io)?;
    let attributes = descriptor.attributes();
    let wide = wide_path(path).map_err(error_to_io)?;
    if unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn open_directory_path(path: &Path) -> Result<fs::File, io::Error> {
    let access = FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | READ_CONTROL;
    create_file_path(
        path,
        access,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS,
        None,
    )
}

fn open_file_path(
    path: &Path,
    desired: u32,
    allow_delete_share: bool,
) -> Result<fs::File, io::Error> {
    let shares = FILE_SHARE_READ
        | FILE_SHARE_WRITE
        | if allow_delete_share {
            FILE_SHARE_DELETE
        } else {
            0
        };
    open_file_path_with_shares(path, desired, shares)
}

fn open_file_path_with_shares(
    path: &Path,
    desired: u32,
    shares: u32,
) -> Result<fs::File, io::Error> {
    let flags = FILE_FLAG_BACKUP_SEMANTICS;
    create_file_path(path, desired, shares, OPEN_EXISTING, flags, None)
}

fn create_file_path(
    path: &Path,
    desired: u32,
    shares: u32,
    disposition: u32,
    flags: u32,
    security: Option<&SECURITY_ATTRIBUTES>,
) -> Result<fs::File, io::Error> {
    let wide = wide_path(path).map_err(error_to_io)?;
    let security = security.map_or(ptr::null(), |value| value as *const _);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            desired,
            shares,
            security,
            disposition,
            flags,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { fs::File::from_raw_handle(handle.cast()) })
}

fn raw_handle(file: &fs::File) -> HANDLE {
    file.as_raw_handle().cast()
}

fn disposition_delete(file: &fs::File) -> Result<(), Error> {
    let information = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            raw_handle(file),
            FileDispositionInfo,
            (&information as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

fn is_missing(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(code) if code == ERROR_FILE_NOT_FOUND as i32 || code == ERROR_PATH_NOT_FOUND as i32
    )
}

fn is_already_exists(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(code) if code == ERROR_ALREADY_EXISTS as i32 || code == ERROR_FILE_EXISTS as i32
    )
}

fn error_to_io(error: Error) -> io::Error {
    io::Error::new(io::ErrorKind::Other, error.to_string())
}

