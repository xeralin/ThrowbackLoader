use alloc::boxed::Box;
use alloc::ffi::CString;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_void};
use core::ptr::{copy_nonoverlapping, slice_from_raw_parts_mut};
use core::slice::from_raw_parts;

use common::config;
use common::fs::{self, Failure, File, WidePath};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::{ASYNC_PENDING, Callback, Context};

const HEADER_SIZE: u32 = 40;
const READ: u32 = 0x1;
const WRITE: u32 = 0x2;
const FILETIME_UNITS_PER_SECOND: u64 = 10_000_000;
const SECONDS_FROM_1601_TO_1970: u64 = 11_644_473_600;

pub struct StorageFile {
    flags: u32,
    path: WidePath,
    data: Vec<u8>,
}

#[repr(C)]
struct FileData {
    name: *mut c_char,
    unknown: *mut u32,
    size: u32,
    padding: u32,
    last_modified: u64,
}

#[repr(C)]
struct FileList {
    count: u32,
    padding: u32,
    files: *mut *mut FileData,
}

unsafe fn save_path(name_utf8: *const c_char) -> Option<WidePath> {
    if name_utf8.is_null() {
        return None;
    }
    let name = unsafe { CStr::from_ptr(name_utf8) }.to_bytes();
    if name.is_empty() || name.contains(&b'/') || name.contains(&b'\\') {
        return None;
    }
    Some(fs::saves_dir(Some(config::app_id())).join(&String::from_utf8_lossy(name)))
}

fn read_save(path: &WidePath) -> Result<Vec<u8>, i32> {
    let file = File::open(path.as_ptr()).map_err(|failure| match failure {
        Failure::Missing => -6,
        Failure::Other => -10,
    })?;
    let size = file.size().ok_or(-10)?;
    if size <= HEADER_SIZE.into() {
        return Err(-6);
    }
    let mut data = vec![0; (size - u64::from(HEADER_SIZE)) as usize];
    let loaded = file.seek(HEADER_SIZE.into()) && file.read(&mut data) == Some(data.len() as u32);
    if loaded { Ok(data) } else { Err(-10) }
}

fn write_save(path: &WidePath, data: &[u8]) -> bool {
    let Ok(file) = File::create(path.temporary().as_ptr(), FILE_SHARE_READ) else {
        return false;
    };
    file.write(&[0; HEADER_SIZE as usize]) && file.write(data) && file.commit(path)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_StorageFileClose(context: *mut Context, handle: i32) -> i32 {
    let Some(context) = (unsafe { context.as_ref() }) else {
        return -2;
    };

    let mut storage = context.storage.lock();
    let Some(file) = storage.files.get(&handle) else {
        return -2;
    };
    if file.flags == WRITE && !file.data.is_empty() && !write_save(&file.path, &file.data) {
        return -10;
    }

    storage.files.remove(&handle);
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_StorageFileDelete(
    context: *mut Context,
    file_name_utf8: *const c_char,
) -> i32 {
    if context.is_null() {
        return -2;
    }
    let Some(path) = (unsafe { save_path(file_name_utf8) }) else {
        return -2;
    };

    match fs::remove(&path) {
        Ok(()) => 0,
        Err(Failure::Missing) => -6,
        Err(Failure::Other) => -10,
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_StorageFileListFree(
    _context: *mut Context,
    storage_file_list: *mut FileList,
) -> i32 {
    if storage_file_list.is_null() {
        return 0;
    }

    unsafe {
        let list = Box::from_raw(storage_file_list);
        let files = Box::from_raw(slice_from_raw_parts_mut(list.files, list.count as usize));
        for &file in &files {
            let file = Box::from_raw(file);
            drop(CString::from_raw(file.name));
            drop(Box::from_raw(file.unknown));
        }
    }
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_StorageFileListGet(
    context: *mut Context,
    out_storage_file_list: *mut *mut FileList,
) -> i32 {
    if context.is_null() || out_storage_file_list.is_null() {
        return -2;
    }

    let files: Box<[_]> = fs::files(&fs::saves_dir(Some(config::app_id())))
        .iter()
        .filter_map(|entry| {
            let name = String::from_utf16_lossy(&entry.name);
            let temporary = name.len() > ".tmp".len() && name.ends_with(".tmp");
            if temporary || entry.size <= HEADER_SIZE.into() {
                return None;
            }
            let seconds = (entry.modified / FILETIME_UNITS_PER_SECOND)
                .wrapping_sub(SECONDS_FROM_1601_TO_1970);
            Some(Box::into_raw(Box::new(FileData {
                name: CString::new(name).ok()?.into_raw(),
                unknown: Box::into_raw(Box::new(0)),
                size: (entry.size - u64::from(HEADER_SIZE)) as u32,
                padding: 0,
                last_modified: seconds.wrapping_mul(1000),
            })))
        })
        .collect();
    let list = FileList {
        count: files.len() as u32,
        padding: 0,
        files: Box::into_raw(files).cast(),
    };

    unsafe { *out_storage_file_list = Box::into_raw(Box::new(list)) };
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_StorageFileOpen(
    context: *mut Context,
    file_name_utf8: *const c_char,
    flags: u32,
    out_handle: *mut i32,
) -> i32 {
    let Some(context) = (unsafe { context.as_ref() }) else {
        return -2;
    };
    if out_handle.is_null() || (flags != READ && flags != WRITE) {
        return -2;
    }
    let Some(path) = (unsafe { save_path(file_name_utf8) }) else {
        return -2;
    };

    let data = if flags == READ {
        match read_save(&path) {
            Ok(data) => data,
            Err(error) => return error,
        }
    } else {
        Vec::new()
    };

    let mut storage = context.storage.lock();
    let handle = storage.next_handle;
    storage.next_handle += 1;
    storage
        .files
        .insert(handle, StorageFile { flags, path, data });
    unsafe { *out_handle = handle };
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_StorageFileRead(
    context: *mut Context,
    handle: i32,
    bytes_to_read: i32,
    bytes_read_offset: u32,
    out_data: *mut c_void,
    out_bytes_read: *mut i32,
    callback: Callback,
    callback_data: *mut c_void,
) -> i32 {
    let Some(context) = (unsafe { context.as_ref() }) else {
        return -2;
    };
    if out_data.is_null() || out_bytes_read.is_null() || bytes_to_read <= 0 {
        return -2;
    }

    let count = {
        let storage = context.storage.lock();
        let Some(file) = storage.files.get(&handle) else {
            return -2;
        };
        if file.flags != READ {
            return -9;
        }

        let available = file
            .data
            .get(bytes_read_offset as usize..)
            .unwrap_or_default();
        let count = available.len().min(bytes_to_read as usize);
        unsafe {
            copy_nonoverlapping(available.as_ptr(), out_data.cast(), count);
            *out_bytes_read = count as i32;
        }
        count
    };

    context.push_callback(callback, callback_data, if count == 0 { -7 } else { 0 });
    ASYNC_PENDING
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_StorageFileWrite(
    context: *mut Context,
    handle: i32,
    data: *const c_void,
    size: i32,
    callback: Callback,
    callback_data: *mut c_void,
) -> i32 {
    let Some(context) = (unsafe { context.as_ref() }) else {
        return -2;
    };
    if data.is_null() || size <= 0 {
        return -2;
    }

    {
        let mut storage = context.storage.lock();
        let Some(file) = storage.files.get_mut(&handle) else {
            return -2;
        };
        if file.flags != WRITE {
            return -9;
        }
        file.data
            .extend_from_slice(unsafe { from_raw_parts(data.cast(), size as usize) });
    }

    context.push_callback(callback, callback_data, 0);
    ASYNC_PENDING
}
