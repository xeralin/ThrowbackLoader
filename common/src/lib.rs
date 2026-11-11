#![no_std]

extern crate alloc;

mod bridge;
mod close_guard;
pub mod config;
pub mod fs;
mod heap;
mod mem;
pub mod sync;

use core::arch::{asm, global_asm};
use core::panic::PanicInfo;

use windows_sys::Win32::Storage::FileSystem::{
    DeleteFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
};
use windows_sys::w;

pub use close_guard::arm_quit_guard;
use fs::File;

global_asm!(
    ".globl _fltused",
    "_fltused = 0",
    ".globl __CxxFrameHandler3",
    "__CxxFrameHandler3:",
    "mov eax, 1",
    "ret",
);

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    unsafe { asm!("ud2", options(noreturn)) }
}

#[macro_export]
macro_rules! exports {
    ($type:ty { $($name:ident => $value:expr,)* }) => {
        $(
            #[unsafe(no_mangle)]
            extern "C" fn $name() -> $type {
                $value
            }
        )*
    };
}

pub fn attach() {
    reset_streaminginstall();
    unsafe { DeleteFileW(w!("sen_client.dll")) };
    close_guard::start();
    bridge::start();
}

fn reset_streaminginstall() {
    let path = w!("streaminginstall.ini");
    if unsafe { GetFileAttributesW(path) } == INVALID_FILE_ATTRIBUTES {
        return;
    }
    if let Ok(file) = File::create(path, FILE_SHARE_READ | FILE_SHARE_WRITE) {
        file.write(b"[MissionToChunk]\r\n[FileToChunk]");
    }
}
