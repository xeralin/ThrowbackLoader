#![no_std]
#![allow(non_snake_case)]

extern crate alloc;

mod save;
mod stubs;

use core::ffi::c_void;
use core::ptr::null_mut;

use common::config;
use windows_sys::Win32::Foundation::{HMODULE, TRUE};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::core::BOOL;

#[repr(C)]
struct Overlapped {
    result: *mut c_void,
    completed: i32,
    reserved: i32,
}

impl Overlapped {
    fn complete(&mut self, code: i32) {
        *self = Self {
            result: null_mut(),
            completed: 1,
            reserved: code,
        };
    }

    fn complete_with(&mut self, result: *mut c_void) {
        *self = Self {
            result,
            completed: 1,
            reserved: 0,
        };
    }
}

#[unsafe(no_mangle)]
extern "system" fn _DllMainCRTStartup(_: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        common::attach();
    }
    TRUE
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPLAY_GetOverlappedOperationResult(
    overlapped: *const Overlapped,
    out_result: *mut i32,
) -> i32 {
    match unsafe { overlapped.as_ref() } {
        Some(overlapped) if !out_result.is_null() && overlapped.completed != 0 => {
            unsafe { *out_result = overlapped.reserved };
            1
        }
        _ => 0,
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPLAY_HasOverlappedOperationCompleted(overlapped: *const Overlapped) -> i32 {
    unsafe { overlapped.as_ref() }.map_or(0, |overlapped| overlapped.completed)
}

#[unsafe(no_mangle)]
extern "C" fn UPLAY_Init() -> i32 {
    config::initialize();
    1
}

#[unsafe(no_mangle)]
extern "C" fn UPLAY_Quit() -> i32 {
    common::arm_quit_guard();
    1
}

#[unsafe(no_mangle)]
extern "C" fn UPLAY_Start() -> i32 {
    config::initialize();
    0
}

#[unsafe(no_mangle)]
extern "C" fn UPLAY_StartCN() -> i32 {
    UPLAY_Start()
}

#[unsafe(no_mangle)]
extern "C" fn UPLAY_Startup() -> i32 {
    UPLAY_Start()
}
