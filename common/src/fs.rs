use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::mem::{forget, zeroed};
use core::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_BAD_NET_NAME, ERROR_BAD_NETPATH, ERROR_BAD_PATHNAME, ERROR_FILE_NOT_FOUND,
    ERROR_FILENAME_EXCED_RANGE, ERROR_INVALID_DRIVE, ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND,
    GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_ALWAYS, CreateDirectoryW, CreateFileW, DeleteFileW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_BEGIN, FILE_CURRENT, FILE_SHARE_READ, FILE_SHARE_WRITE, FindClose,
    FindFirstFileW, FindNextFileW, FlushFileBuffers, GetFileSizeEx, MOVEFILE_REPLACE_EXISTING,
    MOVEFILE_WRITE_THROUGH, MoveFileExW, OPEN_EXISTING, ReadFile, SetFilePointerEx,
    WIN32_FIND_DATAW, WriteFile,
};
use windows_sys::Win32::System::Environment::GetCurrentDirectoryW;
use windows_sys::core::PCWSTR;

const SEPARATOR: u16 = b'\\' as u16;
const SLASH: u16 = b'/' as u16;

pub enum Failure {
    Missing,
    Other,
}

impl Failure {
    fn last() -> Self {
        match unsafe { GetLastError() } {
            ERROR_FILE_NOT_FOUND
            | ERROR_PATH_NOT_FOUND
            | ERROR_INVALID_DRIVE
            | ERROR_NO_MORE_FILES
            | ERROR_BAD_NETPATH
            | ERROR_BAD_NET_NAME
            | ERROR_BAD_PATHNAME
            | ERROR_FILENAME_EXCED_RANGE => Self::Missing,
            _ => Self::Other,
        }
    }
}

pub struct WidePath(Vec<u16>);

impl WidePath {
    pub fn current_dir() -> Self {
        let mut units = vec![0; unsafe { GetCurrentDirectoryW(0, null_mut()) } as usize];
        let length = unsafe { GetCurrentDirectoryW(units.len() as u32, units.as_mut_ptr()) };
        units.truncate(if (length as usize) < units.len() {
            length as usize
        } else {
            0
        });
        units.push(0);
        Self(units)
    }

    pub fn as_ptr(&self) -> PCWSTR {
        self.0.as_ptr()
    }

    pub fn is_empty(&self) -> bool {
        self.units().is_empty()
    }

    pub fn file_name(&self) -> String {
        let units = self.units();
        let start = units
            .iter()
            .rposition(|&unit| unit == SEPARATOR || unit == SLASH);
        String::from_utf16_lossy(&units[start.map_or(0, |at| at + 1)..])
    }

    pub fn join(&self, name: &str) -> Self {
        self.join_wide(&name.encode_utf16().collect::<Vec<_>>())
    }

    pub fn join_wide(&self, name: &[u16]) -> Self {
        let mut units = self.units().to_vec();
        if !matches!(units.last(), None | Some(&SEPARATOR) | Some(&SLASH)) {
            units.push(SEPARATOR);
        }
        units.extend_from_slice(name);
        units.push(0);
        Self(units)
    }

    pub fn temporary(&self) -> Self {
        let mut units = self.units().to_vec();
        units.extend(".tmp".encode_utf16());
        units.push(0);
        Self(units)
    }

    fn units(&self) -> &[u16] {
        &self.0[..self.0.len() - 1]
    }
}

pub struct File(HANDLE);

unsafe impl Send for File {}

impl File {
    pub fn open(path: PCWSTR) -> Result<Self, Failure> {
        Self::new(
            path,
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            OPEN_EXISTING,
        )
    }

    pub fn create(path: PCWSTR, share: u32) -> Result<Self, Failure> {
        Self::new(path, GENERIC_WRITE, share, CREATE_ALWAYS)
    }

    fn new(path: PCWSTR, access: u32, share: u32, disposition: u32) -> Result<Self, Failure> {
        let handle = unsafe {
            CreateFileW(
                path,
                access,
                share,
                null(),
                disposition,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            Err(Failure::last())
        } else {
            Ok(Self(handle))
        }
    }

    pub fn size(&self) -> Option<u64> {
        let mut size = 0;
        (unsafe { GetFileSizeEx(self.0, &mut size) } != 0).then_some(size as u64)
    }

    pub fn seek(&self, position: i64) -> bool {
        unsafe { SetFilePointerEx(self.0, position, null_mut(), FILE_BEGIN) != 0 }
    }

    pub fn position(&self) -> Option<i64> {
        let mut position = 0;
        (unsafe { SetFilePointerEx(self.0, 0, &mut position, FILE_CURRENT) } != 0)
            .then_some(position)
    }

    pub fn read(&self, buffer: &mut [u8]) -> Option<u32> {
        let (count, mut read) = (buffer.len() as u32, 0);
        let done = unsafe { ReadFile(self.0, buffer.as_mut_ptr(), count, &mut read, null_mut()) };
        (done != 0).then_some(read)
    }

    pub fn write(&self, data: &[u8]) -> bool {
        let (count, mut written) = (data.len() as u32, 0);
        let done = unsafe { WriteFile(self.0, data.as_ptr(), count, &mut written, null_mut()) };
        done != 0 && written == count
    }

    pub fn close(self) -> bool {
        let handle = self.0;
        forget(self);
        unsafe { CloseHandle(handle) != 0 }
    }

    pub fn commit(self, path: &WidePath) -> bool {
        let flushed = unsafe { FlushFileBuffers(self.0) } != 0;
        self.close()
            && flushed
            && unsafe {
                MoveFileExW(
                    path.temporary().as_ptr(),
                    path.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            } != 0
    }
}

impl Drop for File {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub struct Entry {
    pub name: Vec<u16>,
    pub size: u64,
    pub modified: u64,
}

pub fn saves_dir(app_id: Option<u32>) -> WidePath {
    let mut directory = WidePath::current_dir().join("Saves");
    unsafe { CreateDirectoryW(directory.as_ptr(), null()) };
    if let Some(app_id) = app_id {
        directory = directory.join(&app_id.to_string());
        unsafe { CreateDirectoryW(directory.as_ptr(), null()) };
    }
    directory
}

pub fn files(directory: &WidePath) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut found: WIN32_FIND_DATAW = unsafe { zeroed() };
    let search = unsafe { FindFirstFileW(directory.join("*").as_ptr(), &mut found) };
    if search == INVALID_HANDLE_VALUE {
        return entries;
    }
    loop {
        if found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
            let length = found.cFileName.iter().position(|&unit| unit == 0);
            let modified = found.ftLastWriteTime;
            entries.push(Entry {
                name: found.cFileName[..length.unwrap_or(found.cFileName.len())].to_vec(),
                size: (found.nFileSizeHigh as u64) << 32 | found.nFileSizeLow as u64,
                modified: (modified.dwHighDateTime as u64) << 32 | modified.dwLowDateTime as u64,
            });
        }
        if unsafe { FindNextFileW(search, &mut found) } == 0 {
            break;
        }
    }
    unsafe { FindClose(search) };
    entries
}

pub fn remove(path: &WidePath) -> Result<(), Failure> {
    if unsafe { DeleteFileW(path.as_ptr()) } != 0 {
        Ok(())
    } else {
        Err(Failure::last())
    }
}
