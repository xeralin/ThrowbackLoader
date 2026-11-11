#![no_std]
#![allow(non_snake_case)]

use core::arch::asm;
use core::ffi::{c_char, c_void};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    unsafe { asm!("ud2", options(noreturn)) }
}

#[unsafe(no_mangle)]
extern "system" fn _DllMainCRTStartup(_: *mut c_void, _: u32, _: *mut c_void) -> i32 {
    1
}

#[unsafe(no_mangle)]
extern "C" fn GetDefaultArgsString() -> *const c_char {
    c"/uplayproductid:635 /belaunch /nologo".as_ptr()
}

#[unsafe(export_name = "?GetDefaultArgsString@DefaultArgs@@YAPEBDXZ")]
extern "C" fn get_default_args_string() -> *const c_char {
    GetDefaultArgsString()
}
