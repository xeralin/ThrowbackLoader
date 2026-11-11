use core::alloc::{GlobalAlloc, Layout};
use core::ptr::null_mut;

use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapAlloc, HeapFree, HeapReAlloc};

const HEAP_ALIGN: usize = 16;

struct ProcessHeap;

unsafe impl GlobalAlloc for ProcessHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.align() > HEAP_ALIGN {
            return null_mut();
        }
        unsafe { HeapAlloc(GetProcessHeap(), 0, layout.size()).cast() }
    }

    unsafe fn dealloc(&self, block: *mut u8, _: Layout) {
        unsafe { HeapFree(GetProcessHeap(), 0, block.cast()) };
    }

    unsafe fn realloc(&self, block: *mut u8, _: Layout, size: usize) -> *mut u8 {
        unsafe { HeapReAlloc(GetProcessHeap(), 0, block.cast(), size).cast() }
    }
}

#[global_allocator]
static HEAP: ProcessHeap = ProcessHeap;
