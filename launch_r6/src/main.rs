#![no_std]
#![no_main]
#![windows_subsystem = "windows"]

extern crate alloc;

use alloc::vec::Vec;
use core::mem::zeroed;
use core::ptr::{null, null_mut};
use core::slice::from_raw_parts;

use common::config::{Config, DEFAULT_ARGS};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ELEVATION_REQUIRED, FALSE, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE,
    LPARAM, MAX_PATH, TRUE, WAIT_TIMEOUT,
};
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal, lstrcmpiW, lstrlenW};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, GetFileAttributesW, GetFullPathNameW, INVALID_FILE_ATTRIBUTES,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Environment::SetCurrentDirectoryW;
use windows_sys::Win32::System::IO::{CreateIoCompletionPort, GetQueuedCompletionStatus};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOBOBJECT_ASSOCIATE_COMPLETION_PORT,
    JobObjectAssociateCompletionPortInformation, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::SystemServices::JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO;
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateProcessW, ExitProcess, GetCurrentProcess, INFINITE, OpenProcess,
    PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, ResumeThread, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible, MB_ICONERROR,
    MB_OK, MessageBoxW, SW_SHOWNORMAL,
};
use windows_sys::core::{BOOL, PCWSTR};
use windows_sys::w;

const DX11_EXECUTABLE: PCWSTR = w!("RainbowSix_DX11.exe");
const VULKAN_EXECUTABLE: PCWSTR = w!("RainbowSix_Vulkan.exe");
const EXECUTABLES: [PCWSTR; 4] = [
    w!("RainbowSixGame.exe"),
    w!("RainbowSix.exe"),
    DX11_EXECUTABLE,
    VULKAN_EXECUTABLE,
];
const SAFETY_POLL_INTERVAL_MS: u32 = 3000;
const SAFETY_MISSING_POLLS: u32 = 2;
const QUOTE: u16 = b'"' as u16;

struct GameJob {
    job: HANDLE,
    port: HANDLE,
}

struct WindowQuery<'a> {
    pids: &'a [u32],
    present: bool,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn units(text: PCWSTR) -> &'static [u16] {
    unsafe { from_raw_parts(text, lstrlenW(text) as usize) }
}

fn is_separator(unit: &u16) -> bool {
    *unit == b'\\' as u16 || *unit == b'/' as u16
}

fn is_blank(unit: &u16) -> bool {
    *unit == b' ' as u16 || *unit == b'\t' as u16
}

fn equals_ignore_case(left: &[u16], right: &[u16]) -> bool {
    let (left_length, right_length) = (left.len() as i32, right.len() as i32);
    unsafe {
        CompareStringOrdinal(
            left.as_ptr(),
            left_length,
            right.as_ptr(),
            right_length,
            TRUE,
        ) == CSTR_EQUAL
    }
}

fn start_program(path: &str) {
    let file: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut command_line = Vec::from([QUOTE]);
    command_line.extend_from_slice(&file[..file.len() - 1]);
    command_line.extend([QUOTE, 0]);

    unsafe {
        let startup_info = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..zeroed()
        };
        let mut process_info: PROCESS_INFORMATION = zeroed();
        if CreateProcessW(
            null(),
            command_line.as_mut_ptr(),
            null(),
            null(),
            FALSE,
            0,
            null(),
            null(),
            &startup_info,
            &mut process_info,
        ) != 0
        {
            CloseHandle(process_info.hThread);
            CloseHandle(process_info.hProcess);
            return;
        }

        if GetLastError() != ERROR_ELEVATION_REQUIRED {
            return;
        }

        let mut full_path = [0; MAX_PATH as usize];
        let length = GetFullPathNameW(file.as_ptr(), MAX_PATH, full_path.as_mut_ptr(), null_mut());
        let mut shell_info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            lpVerb: w!("runas"),
            lpFile: if length != 0 && length < MAX_PATH {
                full_path.as_ptr()
            } else {
                file.as_ptr()
            },
            nShow: SW_SHOWNORMAL,
            ..zeroed()
        };
        ShellExecuteExW(&mut shell_info);
    }
}

fn set_working_directory_to_executable() {
    let mut path = [0; MAX_PATH as usize];
    let length = unsafe { GetModuleFileNameW(null_mut(), path.as_mut_ptr(), MAX_PATH) } as usize;
    if length == 0 || length >= path.len() {
        return;
    }
    if let Some(separator) = path[..length].iter().rposition(is_separator) {
        path[separator] = 0;
        unsafe { SetCurrentDirectoryW(path.as_ptr()) };
    }
}

fn is_game_process(executable: PCWSTR) -> bool {
    EXECUTABLES
        .iter()
        .any(|&name| unsafe { lstrcmpiW(executable, name) } == 0)
}

fn image_directory(process: HANDLE) -> Vec<u16> {
    let mut path = [0; MAX_PATH as usize];
    let mut length = MAX_PATH;
    if unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) } == 0 {
        return Vec::new();
    }
    let path = &path[..length as usize];
    path.iter()
        .rposition(is_separator)
        .map_or(Vec::new(), |separator| path[..separator].to_vec())
}

fn runs_from(pid: u32, directory: &[u16]) -> bool {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid) };
    if process.is_null() {
        return false;
    }
    let process_directory = image_directory(process);
    unsafe { CloseHandle(process) };
    equals_ignore_case(&process_directory, directory)
}

fn find_game_processes() -> Vec<u32> {
    let mut pids = Vec::new();
    let directory = image_directory(unsafe { GetCurrentProcess() });
    if directory.is_empty() {
        return pids;
    }

    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return pids;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..zeroed()
        };
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            if is_game_process(entry.szExeFile.as_ptr())
                && runs_from(entry.th32ProcessID, &directory)
            {
                pids.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    pids
}

unsafe extern "system" fn on_window(window: HWND, parameter: LPARAM) -> BOOL {
    let query = unsafe { &mut *(parameter as *mut WindowQuery) };
    let mut pid = 0;
    unsafe {
        if IsWindowVisible(window) == 0 || !GetWindow(window, GW_OWNER).is_null() {
            return TRUE;
        }
        GetWindowThreadProcessId(window, &mut pid);
    }
    if !query.pids.contains(&pid) {
        return TRUE;
    }
    query.present = true;
    FALSE
}

fn game_window_present() -> bool {
    let pids = find_game_processes();
    if pids.is_empty() {
        return false;
    }

    let mut query = WindowQuery {
        pids: &pids,
        present: false,
    };
    unsafe { EnumWindows(Some(on_window), &raw mut query as LPARAM) };
    query.present
}

fn terminate_game_processes() {
    for pid in find_game_processes() {
        unsafe {
            let process = OpenProcess(PROCESS_TERMINATE, FALSE, pid);
            if !process.is_null() {
                TerminateProcess(process, 0);
                CloseHandle(process);
            }
        }
    }
}

fn is_file(path: PCWSTR) -> bool {
    let attributes = unsafe { GetFileAttributesW(path) };
    attributes != INVALID_FILE_ATTRIBUTES && attributes & FILE_ATTRIBUTE_DIRECTORY == 0
}

fn has_argument(args: &[u16], argument: &str) -> bool {
    let argument = wide(argument);
    args.split(is_blank)
        .any(|token| equals_ignore_case(token, &argument))
}

fn find_installed_executable(args: &[u16]) -> Option<PCWSTR> {
    if has_argument(args, "/dx11") && is_file(DX11_EXECUTABLE) {
        return Some(DX11_EXECUTABLE);
    }
    if has_argument(args, "/vulkan") && is_file(VULKAN_EXECUTABLE) {
        return Some(VULKAN_EXECUTABLE);
    }
    EXECUTABLES
        .into_iter()
        .find(|&executable| is_file(executable))
}

fn create_game_job() -> Option<GameJob> {
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return None;
        }
        let port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, null_mut(), 0, 1);
        if port.is_null() {
            CloseHandle(job);
            return None;
        }
        let info = JOBOBJECT_ASSOCIATE_COMPLETION_PORT {
            CompletionKey: job,
            CompletionPort: port,
        };
        if SetInformationJobObject(
            job,
            JobObjectAssociateCompletionPortInformation,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        ) == 0
        {
            CloseHandle(port);
            CloseHandle(job);
            return None;
        }
        Some(GameJob { job, port })
    }
}

fn start_game(executable: PCWSTR, args: &[u16], game_job: Option<&GameJob>) -> Option<HANDLE> {
    let mut command_line = Vec::from([QUOTE]);
    command_line.extend_from_slice(units(executable));
    command_line.extend([QUOTE, b' ' as u16]);
    command_line.extend_from_slice(args);
    command_line.push(0);

    unsafe {
        let startup_info = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..zeroed()
        };
        let mut process_info: PROCESS_INFORMATION = zeroed();
        if CreateProcessW(
            null(),
            command_line.as_mut_ptr(),
            null(),
            null(),
            FALSE,
            CREATE_SUSPENDED,
            null(),
            null(),
            &startup_info,
            &mut process_info,
        ) == 0
        {
            return None;
        }
        if let Some(game_job) = game_job {
            AssignProcessToJobObject(game_job.job, process_info.hProcess);
        }
        ResumeThread(process_info.hThread);
        CloseHandle(process_info.hThread);
        Some(process_info.hProcess)
    }
}

fn wait_for_game_exit(game_job: &GameJob) {
    let mut window_seen = false;
    let mut missing_polls = 0;
    loop {
        let (mut code, mut key, mut overlapped) = (0, 0, null_mut());
        unsafe {
            if GetQueuedCompletionStatus(
                game_job.port,
                &mut code,
                &mut key,
                &mut overlapped,
                SAFETY_POLL_INTERVAL_MS,
            ) != 0
            {
                if code == JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO {
                    return;
                }
                continue;
            }
            if GetLastError() != WAIT_TIMEOUT {
                return;
            }
        }
        if game_window_present() {
            window_seen = true;
            missing_polls = 0;
        } else if window_seen {
            missing_polls += 1;
            if missing_polls >= SAFETY_MISSING_POLLS {
                unsafe { TerminateJobObject(game_job.job, 0) };
                return;
            }
        }
    }
}

fn show_error(message: PCWSTR) {
    unsafe {
        MessageBoxW(
            null_mut(),
            message,
            w!("ThrowbackLoader"),
            MB_OK | MB_ICONERROR,
        )
    };
}

fn run() -> u32 {
    set_working_directory_to_executable();
    terminate_game_processes();

    let config = Config::load();
    let args = config
        .as_ref()
        .and_then(|config| config.args.as_deref())
        .unwrap_or(DEFAULT_ARGS);
    let args = wide(args);

    let Some(executable) = find_installed_executable(&args) else {
        show_error(w!("No R6S executable was found in this folder"));
        return 1;
    };

    for program in config.iter().flat_map(|config| &config.autorun) {
        start_program(program);
    }

    let game_job = create_game_job();
    let Some(game_process) = start_game(executable, &args, game_job.as_ref()) else {
        let mut message = wide("Failed to launch ");
        message.extend_from_slice(units(executable));
        message.push(0);
        show_error(message.as_ptr());
        return 1;
    };

    unsafe {
        match game_job {
            Some(game_job) => {
                CloseHandle(game_process);
                wait_for_game_exit(&game_job);
            }
            None => {
                WaitForSingleObject(game_process, INFINITE);
                CloseHandle(game_process);
                terminate_game_processes();
            }
        }
    }
    0
}

#[unsafe(no_mangle)]
extern "C" fn mainCRTStartup() -> ! {
    unsafe { ExitProcess(run()) }
}
