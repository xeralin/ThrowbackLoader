#![no_std]
#![allow(non_snake_case)]

extern crate alloc;

mod storage;
mod stubs;

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use core::ffi::{c_char, c_void};
use core::ptr::{null_mut, slice_from_raw_parts_mut};

use common::config;
use common::sync::Mutex;
use windows_sys::Win32::Foundation::{HMODULE, TRUE};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::core::BOOL;

use storage::StorageFile;

const ASYNC_PENDING: i32 = 0x10000;

type Callback = Option<unsafe extern "C" fn(i32, *mut c_void)>;

struct PendingCallback {
    callback: Callback,
    result: i32,
    data: *mut c_void,
}

struct Storage {
    files: BTreeMap<i32, StorageFile>,
    next_handle: i32,
}

struct Context {
    callbacks: Mutex<VecDeque<PendingCallback>>,
    storage: Mutex<Storage>,
}

impl Context {
    fn push_callback(&self, callback: Callback, data: *mut c_void, result: i32) {
        self.callbacks.lock().push_back(PendingCallback {
            callback,
            result,
            data,
        });
    }

    fn pop_callback(&self) -> Option<PendingCallback> {
        self.callbacks.lock().pop_front()
    }
}

#[repr(C)]
struct ChunkList {
    count: u32,
    padding: u32,
    chunks: *mut u32,
}

#[repr(C)]
struct Product {
    app_id: u32,
    kind: u32,
    unknown: [u32; 4],
}

#[repr(C)]
struct ProductList {
    count: u32,
    padding: u32,
    products: *mut *mut Product,
}

unsafe fn output<T>(context: *mut Context, out: *mut T, value: T) -> i32 {
    if context.is_null() || out.is_null() {
        return -2;
    }
    unsafe { *out = value };
    0
}

#[unsafe(no_mangle)]
extern "system" fn _DllMainCRTStartup(_: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        common::attach();
    }
    TRUE
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_AchievementListGet(
    context: *mut Context,
    _user_id_utf8: *const c_char,
    _filter: u32,
    _out_achievement_list: *mut c_void,
    callback: Callback,
    callback_data: *mut c_void,
) -> i32 {
    let Some(context) = (unsafe { context.as_ref() }) else {
        return -2;
    };
    context.push_callback(callback, callback_data, -4);
    0x2000
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_ApplicationIdGet(
    context: *mut Context,
    out_app_id: *mut *const c_char,
) -> i32 {
    unsafe { output(context, out_app_id, c"R6ThrowbackGameId".as_ptr()) }
}

#[unsafe(no_mangle)]
extern "C" fn UPC_ContextCreate() -> *mut Context {
    Box::into_raw(Box::new(Context {
        callbacks: Mutex::new(VecDeque::new()),
        storage: Mutex::new(Storage {
            files: BTreeMap::new(),
            next_handle: 1,
        }),
    }))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_ContextFree(context: *mut Context) -> i32 {
    if context.is_null() {
        return -2;
    }
    drop(unsafe { Box::from_raw(context) });
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_CPUScoreGet(context: *mut Context, out_score: *mut u32) -> i32 {
    unsafe { output(context, out_score, 0x1000) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_EmailGet_Extended(
    context: *mut Context,
    out_email: *mut *const c_char,
) -> i32 {
    unsafe { output(context, out_email, config::EMAIL.as_ptr()) }
}

#[unsafe(no_mangle)]
extern "C" fn UPC_ErrorToString(error: i32) -> *const c_char {
    let text = match error {
        -1 => c"Declined",
        -2 => c"Invalid arguments",
        -3 => c"Uninitialized subsystem",
        -4 => c"Communication error",
        -5 => c"Memory error",
        -6 => c"Not found",
        -7 => c"End of file",
        -8 => c"Limit reached",
        -9 => c"Unauthorized action",
        -10 => c"Internal error",
        -11 => c"Operation aborted",
        -13 => c"Failed precondition",
        -14 => c"Unavailable",
        _ => c"Unknown error",
    };
    text.as_ptr()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_GPUScoreGet(
    context: *mut Context,
    out_score: *mut u32,
    out_confidence_level: *mut f32,
) -> i32 {
    if context.is_null() || out_score.is_null() || out_confidence_level.is_null() {
        return -2;
    }
    unsafe {
        *out_score = 0x1000;
        *out_confidence_level = 1.0;
    }
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_IdGet_Extended(context: *mut Context, out_id: *mut *const c_char) -> i32 {
    unsafe { output(context, out_id, config::user_id()) }
}

#[unsafe(no_mangle)]
extern "C" fn UPC_Init(_version: u32, app_id: u32) -> i32 {
    config::initialize();
    config::set_app_id(app_id);
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_InstallChunkListFree(
    context: *mut Context,
    chunk_list: *mut ChunkList,
) -> i32 {
    if context.is_null() || chunk_list.is_null() {
        return -2;
    }
    drop(unsafe { Box::from_raw(chunk_list) });
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_InstallChunkListGet(
    context: *mut Context,
    out_chunk_list: *mut *mut ChunkList,
) -> i32 {
    if context.is_null() || out_chunk_list.is_null() {
        return -2;
    }
    let list = ChunkList {
        count: 0,
        padding: 0,
        chunks: null_mut(),
    };
    unsafe { *out_chunk_list = Box::into_raw(Box::new(list)) };
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_InstallLanguageGet_Extended(
    context: *mut Context,
    out_install_language: *mut *const c_char,
) -> i32 {
    unsafe { output(context, out_install_language, config::LANGUAGE.as_ptr()) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_NameGet_Extended(
    context: *mut Context,
    out_name: *mut *const c_char,
) -> i32 {
    unsafe { output(context, out_name, config::username()) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_ProductListFree(
    _context: *mut Context,
    product_list: *mut ProductList,
) -> i32 {
    if product_list.is_null() {
        return 0;
    }
    unsafe {
        let list = Box::from_raw(product_list);
        let products = Box::from_raw(slice_from_raw_parts_mut(list.products, list.count as usize));
        for &product in &products {
            drop(Box::from_raw(product));
        }
    }
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_ProductListGet(
    context: *mut Context,
    _user_id_utf8: *const c_char,
    _filter: u32,
    out_product_list: *mut *mut ProductList,
    callback: Callback,
    callback_data: *mut c_void,
) -> i32 {
    let Some(context) = (unsafe { context.as_ref() }) else {
        return -2;
    };
    if out_product_list.is_null() {
        return -2;
    }
    let product = Product {
        app_id: config::app_id(),
        kind: 1,
        unknown: [1, 3, 0, 1],
    };
    let products: Box<[_]> = Box::new([Box::into_raw(Box::new(product))]);
    let list = ProductList {
        count: 1,
        padding: 0,
        products: Box::into_raw(products).cast(),
    };
    unsafe { *out_product_list = Box::into_raw(Box::new(list)) };
    context.push_callback(callback, callback_data, 0);
    ASYNC_PENDING
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_StoreIsEnabled_Extended(
    context: *mut Context,
    out_enabled: *mut bool,
) -> i32 {
    unsafe { output(context, out_enabled, false) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_TicketGet_Extended(
    context: *mut Context,
    out_ticket: *mut *const c_char,
) -> i32 {
    unsafe { output(context, out_ticket, config::TICKET.as_ptr()) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn UPC_Update(context: *mut Context) -> i32 {
    let Some(context) = (unsafe { context.as_ref() }) else {
        return -2;
    };
    while let Some(pending) = context.pop_callback() {
        if let Some(callback) = pending.callback {
            unsafe { callback(pending.result, pending.data) };
        }
    }
    0
}
