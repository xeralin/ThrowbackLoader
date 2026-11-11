use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};
use core::ptr::{null, null_mut, slice_from_raw_parts_mut};
use core::slice::{from_raw_parts, from_raw_parts_mut};

use common::fs::{self, Failure, File, WidePath};
use common::sync::Mutex;
use windows_sys::Win32::Globalization::{CP_UTF8, WideCharToMultiByte};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::Overlapped;

const HEADER_SIZE: u32 = 0x228;
const NAME_OFFSET: i64 = 0x28;
const NAME_SIZE: usize = 0x200;

static SAVES: Mutex<BTreeMap<u32, OpenSave>> = Mutex::new(BTreeMap::new());

#[repr(C)]
struct SaveGame {
    slot: u32,
    name: *mut c_char,
    size: u32,
}

#[repr(C)]
struct SaveGameList {
    count: usize,
    games: *mut *mut SaveGame,
}

enum OpenSave {
    Reading(File),
    Writing {
        file: File,
        name: Vec<u16>,
        failed: bool,
    },
}

fn save_path(slot: u32) -> WidePath {
    fs::saves_dir(None).join(&slot.to_string())
}

fn parse_slot(name: &[u16]) -> Option<u32> {
    name.iter()
        .try_fold(0u32, |slot, &unit| {
            let digit = char::from_u32(unit.into())?.to_digit(10)?;
            slot.checked_mul(10)?.checked_add(digit)
        })
        .filter(|&slot| slot != 0)
}

fn open(saves: &mut BTreeMap<u32, OpenSave>, slot: u32, mode: u32) -> i32 {
    if slot == 0 {
        return 6;
    }
    if saves.contains_key(&slot) {
        return 8;
    }
    if mode > 1 {
        return 1;
    }

    let path = save_path(slot);
    if mode == 0 {
        let file = match File::open(path.as_ptr()) {
            Ok(file) => file,
            Err(Failure::Missing) => return 3,
            Err(Failure::Other) => return 6,
        };
        return match file.size() {
            None => 6,
            Some(size) if size <= HEADER_SIZE.into() => 3,
            Some(_) => {
                saves.insert(slot, OpenSave::Reading(file));
                0
            }
        };
    }

    let Ok(file) = File::create(path.temporary().as_ptr(), FILE_SHARE_READ) else {
        return 6;
    };
    if !file.seek(HEADER_SIZE.into()) {
        return 6;
    }
    let name = "Unnamed".encode_utf16().collect();
    saves.insert(
        slot,
        OpenSave::Writing {
            file,
            name,
            failed: false,
        },
    );
    0
}

fn read_game(directory: &WidePath, file_name: &[u16]) -> Option<SaveGame> {
    let slot = parse_slot(file_name)?;
    let file = File::open(directory.join_wide(file_name).as_ptr()).ok()?;
    let size = file.size()? as u32;
    let mut name_field = [0; NAME_SIZE];
    if size <= HEADER_SIZE
        || !file.seek(NAME_OFFSET)
        || file.read(&mut name_field) != Some(NAME_SIZE as u32)
    {
        return None;
    }
    let mut wide_name = [0; NAME_SIZE / size_of::<u16>()];
    for (unit, bytes) in wide_name.iter_mut().zip(name_field.as_chunks().0) {
        *unit = u16::from_le_bytes(*bytes);
    }
    wide_name[wide_name.len() - 1] = 0;
    let mut name = Box::new([0u8; NAME_SIZE]);
    unsafe {
        WideCharToMultiByte(
            CP_UTF8,
            0,
            wide_name.as_ptr(),
            -1,
            name.as_mut_ptr(),
            NAME_SIZE as i32 - 1,
            null(),
            null_mut(),
        )
    };
    Some(SaveGame {
        slot,
        name: Box::into_raw(name).cast(),
        size: size - HEADER_SIZE,
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPLAY_SAVE_GetSavegames(
    out_games_list: *mut *mut SaveGameList,
    overlapped: *mut Overlapped,
) -> i32 {
    let Some(overlapped) = (unsafe { overlapped.as_mut() }) else {
        return 0;
    };
    if out_games_list.is_null() {
        return 0;
    }

    let directory = fs::saves_dir(None);
    let games: Box<[_]> = fs::files(&directory)
        .iter()
        .filter_map(|entry| read_game(&directory, &entry.name))
        .map(|game| Box::into_raw(Box::new(game)))
        .collect();
    let list = SaveGameList {
        count: games.len(),
        games: Box::into_raw(games).cast(),
    };

    unsafe { *out_games_list = Box::into_raw(Box::new(list)) };
    overlapped.complete(0);
    1
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPLAY_SAVE_Remove(slot: u32, overlapped: *mut Overlapped) -> i32 {
    let Some(overlapped) = (unsafe { overlapped.as_mut() }) else {
        return 0;
    };

    let saves = SAVES.lock();
    let result = if slot == 0 {
        1
    } else if saves.contains_key(&slot) {
        8
    } else {
        match fs::remove(&save_path(slot)) {
            Ok(()) => 0,
            Err(Failure::Missing) => 3,
            Err(Failure::Other) => 6,
        }
    };

    overlapped.complete(result);
    (result == 0).into()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPLAY_SAVE_SetName(slot: u32, name_utf8: *const c_char) -> i32 {
    let mut saves = SAVES.lock();
    match saves.get_mut(&slot) {
        Some(OpenSave::Writing { name, .. }) if !name_utf8.is_null() => {
            let text = unsafe { CStr::from_ptr(name_utf8) }.to_bytes();
            *name = String::from_utf8_lossy(text).encode_utf16().collect();
            1
        }
        _ => 0,
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPLAY_SAVE_Open(
    slot: u32,
    mode: u32,
    out_slot: *mut u32,
    overlapped: *mut Overlapped,
) -> i32 {
    let Some(overlapped) = (unsafe { overlapped.as_mut() }) else {
        return 0;
    };
    if out_slot.is_null() {
        return 0;
    }

    let mut saves = SAVES.lock();
    let result = open(&mut saves, slot, mode);
    if result != 0 {
        overlapped.complete(result);
        return 0;
    }

    unsafe { *out_slot = slot };
    overlapped.complete_with(out_slot.cast());
    1
}

#[unsafe(no_mangle)]
extern "C" fn UPLAY_SAVE_Close(slot: u32) -> i32 {
    let mut saves = SAVES.lock();
    let (file, name, failed) = match saves.remove(&slot) {
        None => return 0,
        Some(OpenSave::Reading(file)) => return file.close().into(),
        Some(OpenSave::Writing { file, name, failed }) => (file, name, failed),
    };

    let path = save_path(slot);
    if failed
        || file
            .position()
            .is_none_or(|position| position <= HEADER_SIZE.into())
    {
        drop(file);
        let _ = fs::remove(&path.temporary());
        return (!failed).into();
    }

    let mut name_field = [0; NAME_SIZE];
    let units = name_field.as_chunks_mut().0;
    let capacity = units.len() - 1;
    for (target, unit) in units.iter_mut().zip(name.iter().take(capacity)) {
        *target = unit.to_le_bytes();
    }

    if !file.seek(NAME_OFFSET) || !file.write(&name_field) {
        return 0;
    }
    file.commit(&path).into()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPLAY_SAVE_Read(
    slot: u32,
    bytes_to_read: u32,
    bytes_read_offset: u32,
    out_data: *mut *mut u8,
    out_bytes_read: *mut u32,
    overlapped: *mut Overlapped,
) -> i32 {
    let Some(overlapped) = (unsafe { overlapped.as_mut() }) else {
        return 0;
    };
    if out_data.is_null() || unsafe { *out_data }.is_null() || out_bytes_read.is_null() {
        return 0;
    }

    let saves = SAVES.lock();
    let file = match saves.get(&slot) {
        Some(OpenSave::Reading(file)) => file,
        other => {
            overlapped.complete(if other.is_none() { 1 } else { 8 });
            return 0;
        }
    };

    let position = HEADER_SIZE.wrapping_add(bytes_read_offset) as i32;
    let bytes_read = file
        .seek(position.into())
        .then(|| file.read(unsafe { from_raw_parts_mut(*out_data, bytes_to_read as usize) }))
        .flatten();
    let Some(bytes_read) = bytes_read else {
        overlapped.complete(6);
        return 0;
    };

    unsafe { *out_bytes_read = bytes_read };
    overlapped.complete_with(unsafe { *out_data }.cast());
    1
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPLAY_SAVE_Write(
    slot: u32,
    size: u32,
    data: *mut *mut u8,
    overlapped: *mut Overlapped,
) -> i32 {
    let Some(overlapped) = (unsafe { overlapped.as_mut() }) else {
        return 0;
    };
    if data.is_null() {
        return 0;
    }

    let mut saves = SAVES.lock();
    let (file, failed) = match saves.get_mut(&slot) {
        Some(OpenSave::Writing { file, failed, .. }) => (file, failed),
        other => {
            overlapped.complete(if other.is_none() { 3 } else { 8 });
            return 0;
        }
    };

    let data = unsafe { *data };
    let written =
        size == 0 || !data.is_null() && file.write(unsafe { from_raw_parts(data, size as usize) });
    if !written {
        *failed = true;
        overlapped.complete(6);
        return 0;
    }

    overlapped.complete_with(data.cast());
    1
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPLAY_SAVE_ReleaseGameList(games_list: *mut SaveGameList) -> i32 {
    if games_list.is_null() {
        return 0;
    }

    unsafe {
        let list = Box::from_raw(games_list);
        let games = Box::from_raw(slice_from_raw_parts_mut(list.games, list.count));
        for &game in &games {
            let game = Box::from_raw(game);
            drop(Box::from_raw(game.name.cast::<[u8; NAME_SIZE]>()));
        }
    }
    1
}
