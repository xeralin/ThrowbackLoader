use core::ffi::c_void;
use core::ptr::{null, null_mut};
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, Ordering::Relaxed};

use windows_sys::Win32::Foundation::{
    CloseHandle, FALSE, HWND, LPARAM, LRESULT, TRUE, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateThread, GetCurrentProcess, GetCurrentProcessId, ResetEvent, SetEvent,
    Sleep, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CWPSTRUCT, CallNextHookEx, EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId,
    HC_ACTION, IsWindow, IsWindowVisible, SC_CLOSE, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_CALLWNDPROC, WM_CLOSE, WM_DESTROY, WM_SYSCOMMAND,
};
use windows_sys::core::{BOOL, PCSTR, PCWSTR};
use windows_sys::{s, w};

const WINDOW_POLL_INTERVAL_MS: u32 = 500;
const GUARD_POLL_INTERVAL_MS: u32 = 1000;
const REAPPEAR_ATTEMPTS: u32 = 6;
const GRACE_PERIOD_MS: u32 = 3000;
const UNNEUTER_DELAY_TICKS: u32 = 20;
const RET: u8 = 0xC3;

static TERMINATE: Prologue = Prologue::new();
static NT_TERMINATE: Prologue = Prologue::new();
static HOOK: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static CLOSE_EVENT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WINDOW: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static QUIT_ARMED: AtomicBool = AtomicBool::new(false);

struct Prologue {
    function: AtomicPtr<u8>,
    original: AtomicU8,
}

impl Prologue {
    const fn new() -> Self {
        Self {
            function: AtomicPtr::new(null_mut()),
            original: AtomicU8::new(0),
        }
    }

    fn capture(&self, module: PCWSTR, name: PCSTR, fallback: u8) {
        let Some(function) = (unsafe { GetProcAddress(GetModuleHandleW(module), name) }) else {
            return;
        };
        let function = function as *mut u8;
        let byte = unsafe { *function };
        self.original
            .store(if byte == RET { fallback } else { byte }, Relaxed);
        self.function.store(function, Relaxed);
    }

    fn restore(&self) {
        let function = self.function.load(Relaxed);
        let mut protection = 0;
        if function.is_null()
            || unsafe {
                VirtualProtect(function.cast(), 1, PAGE_EXECUTE_READWRITE, &mut protection)
            } == 0
        {
            return;
        }
        unsafe {
            *function = self.original.load(Relaxed);
            VirtualProtect(function.cast(), 1, protection, &mut protection);
        }
    }

    fn is_neutered(&self) -> bool {
        let function = self.function.load(Relaxed);
        !function.is_null() && unsafe { *function } == RET
    }
}

enum Unneuter {
    Watching,
    Counting(u32),
    Done,
}

impl Unneuter {
    fn tick(&mut self) {
        match self {
            Self::Watching => {
                if NT_TERMINATE.is_neutered() {
                    *self = Self::Counting(UNNEUTER_DELAY_TICKS);
                }
            }
            Self::Counting(ticks) => {
                *ticks -= 1;
                if *ticks == 0 {
                    restore_self_terminate();
                    *self = Self::Done;
                }
            }
            Self::Done => {}
        }
    }
}

pub fn start() {
    TERMINATE.capture(w!("kernel32.dll"), s!("TerminateProcess"), 0x48);
    NT_TERMINATE.capture(w!("ntdll.dll"), s!("NtTerminateProcess"), 0x4C);
    let event = unsafe { CreateEventW(null(), TRUE, FALSE, null()) };
    if event.is_null() {
        return;
    }
    CLOSE_EVENT.store(event, Relaxed);
    spawn(guard_thread);
}

pub fn arm_quit_guard() {
    if !QUIT_ARMED.swap(true, Relaxed) {
        spawn(quit_thread);
    }
}

fn spawn(routine: unsafe extern "system" fn(*mut c_void) -> u32) {
    let thread = unsafe { CreateThread(null(), 0, Some(routine), null(), 0, null_mut()) };
    if !thread.is_null() {
        unsafe { CloseHandle(thread) };
    }
}

fn restore_self_terminate() {
    TERMINATE.restore();
    NT_TERMINATE.restore();
}

fn terminate() {
    restore_self_terminate();
    unsafe { TerminateProcess(GetCurrentProcess(), 0) };
}

unsafe extern "system" fn find_main_window(window: HWND, parameter: LPARAM) -> BOOL {
    let mut process = 0;
    unsafe {
        if IsWindowVisible(window) == 0 || !GetWindow(window, GW_OWNER).is_null() {
            return TRUE;
        }
        GetWindowThreadProcessId(window, &mut process);
        if process != GetCurrentProcessId() {
            return TRUE;
        }
        *(parameter as *mut HWND) = window;
    }
    FALSE
}

fn find_current_window() -> HWND {
    let mut window: HWND = null_mut();
    unsafe { EnumWindows(Some(find_main_window), &raw mut window as LPARAM) };
    window
}

fn wait_for_main_window() -> HWND {
    loop {
        let window = find_current_window();
        if !window.is_null() {
            return window;
        }
        unsafe { Sleep(WINDOW_POLL_INTERVAL_MS) };
    }
}

fn wait_for_new_window() -> HWND {
    for _ in 0..REAPPEAR_ATTEMPTS {
        let window = find_current_window();
        if !window.is_null() {
            return window;
        }
        unsafe { Sleep(WINDOW_POLL_INTERVAL_MS) };
    }
    null_mut()
}

unsafe extern "system" fn on_window_message(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let message = unsafe { &*(lparam as *const CWPSTRUCT) };
        if message.hwnd == WINDOW.load(Relaxed) {
            let user_close = message.message == WM_CLOSE
                || (message.message == WM_SYSCOMMAND
                    && message.wParam & 0xFFF0 == SC_CLOSE as usize);
            if user_close || message.message == WM_DESTROY {
                if user_close {
                    restore_self_terminate();
                }
                unsafe { SetEvent(CLOSE_EVENT.load(Relaxed)) };
            }
        }
    }
    unsafe { CallNextHookEx(HOOK.load(Relaxed), code, wparam, lparam) }
}

fn hook_window_thread(window: HWND, hooked_thread: &mut u32) {
    WINDOW.store(window, Relaxed);
    let thread = unsafe { GetWindowThreadProcessId(window, null_mut()) };
    if thread == *hooked_thread {
        return;
    }
    let hook = HOOK.load(Relaxed);
    if !hook.is_null() {
        unsafe { UnhookWindowsHookEx(hook) };
    }
    let hook =
        unsafe { SetWindowsHookExW(WH_CALLWNDPROC, Some(on_window_message), null_mut(), thread) };
    HOOK.store(hook, Relaxed);
    *hooked_thread = thread;
}

unsafe extern "system" fn quit_thread(_: *mut c_void) -> u32 {
    unsafe { Sleep(GRACE_PERIOD_MS) };
    terminate();
    0
}

unsafe extern "system" fn guard_thread(_: *mut c_void) -> u32 {
    let close_event = CLOSE_EVENT.load(Relaxed);
    let mut hooked_thread = 0;
    let mut unneuter = Unneuter::Watching;
    loop {
        let mut window = wait_for_main_window();
        hook_window_thread(window, &mut hooked_thread);
        let mut closing = false;

        while !closing {
            unneuter.tick();
            if unsafe { WaitForSingleObject(close_event, GUARD_POLL_INTERVAL_MS) } == WAIT_OBJECT_0
            {
                closing = true;
            } else if unsafe { IsWindow(window) } == 0 {
                window = wait_for_new_window();
                if window.is_null() {
                    closing = true;
                } else {
                    hook_window_thread(window, &mut hooked_thread);
                }
            }
        }

        unsafe { Sleep(GRACE_PERIOD_MS) };
        let survivor = find_current_window();
        if unsafe { IsWindow(window) } != 0 || survivor.is_null() {
            terminate();
        }
        WINDOW.store(survivor, Relaxed);
        unsafe { ResetEvent(close_event) };
    }
}
