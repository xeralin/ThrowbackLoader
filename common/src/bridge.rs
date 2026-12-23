use alloc::vec;
use core::ffi::{CStr, c_void};
use core::mem::{transmute_copy, zeroed};
use core::ptr::{copy_nonoverlapping, null, null_mut};
use core::slice::from_raw_parts;
use core::sync::atomic::{AtomicPtr, AtomicU8, Ordering::Relaxed};

use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, HMODULE, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
    IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_INFO, IP_ADAPTER_UNICAST_ADDRESS_LH,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{ADDRINFOA, AF_INET, HOSTENT, SOCKADDR, SOCKADDR_IN};
use windows_sys::Win32::System::Diagnostics::Debug::{FlushInstructionCache, IMAGE_NT_HEADERS64};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
    VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::Performance::QueryPerformanceCounter;
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, GetTickCount64, SYSTEM_INFO};
use windows_sys::Win32::System::SystemServices::IMAGE_DOS_HEADER;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};
use windows_sys::core::PCSTR;
use windows_sys::{s, w};

const BRIDGED_TIMESTAMPS: [u32; 4] = [0x5654d137, 0x56a7e86f, 0x5728f897, 0x57c9b536];
const VPN_NAMES: [&[u8]; 2] = [b"throwback", b"radmin"];
const ADAPTER_BUFFER_BYTES: u32 = 32 * 1024;
const ADAPTER_ATTEMPTS: u32 = 3;
const SLOT_BYTES: usize = 48;
const TRAMPOLINE_OFFSET: usize = 16;
const JUMP_BYTES: usize = 5;
const PROLOGUE_BYTES: usize = 12;

#[repr(C, packed)]
struct Unaligned<T>(T);

type GetHostName = unsafe extern "system" fn(*mut u8, i32) -> i32;
type ListAdapters =
    unsafe extern "system" fn(u32, u32, *const c_void, *mut c_void, *mut u32) -> u32;
type GetAddrInfo =
    unsafe extern "system" fn(PCSTR, PCSTR, *const ADDRINFOA, *mut *mut ADDRINFOA) -> i32;
type GetHostByName = unsafe extern "system" fn(PCSTR) -> *mut HOSTENT;
type GetAdaptersInfo = unsafe extern "system" fn(*mut IP_ADAPTER_INFO, *mut u32) -> u32;

static MAC: [AtomicU8; 6] = [const { AtomicU8::new(0) }; 6];
static GETHOSTNAME: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static LIST_ADAPTERS: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static GETADDRINFO: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static GETHOSTBYNAME: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static GET_ADAPTERS_INFO: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

pub fn start() {
    unsafe {
        let base = GetModuleHandleW(null()) as usize;
        let headers = base + (*(base as *const IMAGE_DOS_HEADER)).e_lfanew as usize;
        let timestamp = (*(headers as *const IMAGE_NT_HEADERS64))
            .FileHeader
            .TimeDateStamp;
        if BRIDGED_TIMESTAMPS.contains(&timestamp) {
            install_hooks();
        }
    }
}

unsafe fn install_hooks() {
    unsafe {
        let ws2 = GetModuleHandleW(w!("ws2_32.dll"));
        let iphlpapi = GetModuleHandleW(w!("iphlpapi.dll"));
        if ws2.is_null() || iphlpapi.is_null() {
            return;
        }
        let gethostname = GetProcAddress(ws2, s!("gethostname"));
        let list_adapters = GetProcAddress(iphlpapi, s!("GetAdaptersAddresses"));
        let (Some(gethostname), Some(list_adapters)) = (gethostname, list_adapters) else {
            return;
        };
        GETHOSTNAME.store(gethostname as *mut c_void, Relaxed);
        LIST_ADAPTERS.store(list_adapters as *mut c_void, Relaxed);
        for (slot, byte) in MAC.iter().zip(make_mac()) {
            slot.store(byte, Relaxed);
        }
        install_hook(
            ws2,
            s!("getaddrinfo"),
            getaddrinfo_hook as *const c_void,
            &GETADDRINFO,
        );
        install_hook(
            ws2,
            s!("gethostbyname"),
            gethostbyname_hook as *const c_void,
            &GETHOSTBYNAME,
        );
        install_hook(
            iphlpapi,
            s!("GetAdaptersInfo"),
            get_adapters_info_hook as *const c_void,
            &GET_ADAPTERS_INFO,
        );
    }
}

fn prologue(code: &[u8]) -> Option<usize> {
    let mut length = 0;
    while length < JUMP_BYTES {
        length += match code.get(length..)? {
            [0x50..=0x57, ..] => 1,
            [0x40 | 0x41, 0x50..=0x57, ..] => 2,
            [0x48, 0x8B, 0xC4, ..] | [0x4C, 0x8B, 0xDC, ..] => 3,
            [0x48 | 0x4C, 0x89, modrm, _, ..] if modrm & 0xC7 == 0x40 => 4,
            [0x49 | 0x4D, 0x89, modrm, _, ..] if modrm & 0xC7 == 0x43 => 4,
            [0x48 | 0x4C, 0x89, modrm, 0x24, _, ..] if modrm & 0xC7 == 0x44 => 5,
            [0x48, 0x83, 0xEC, _, ..] => 4,
            [0x48, 0x81, 0xEC, _, _, _, _, ..] => 7,
            _ => return None,
        };
    }
    Some(length)
}

unsafe fn install_hook(
    module: HMODULE,
    name: PCSTR,
    detour: *const c_void,
    original: &AtomicPtr<c_void>,
) {
    let mut protection = 0;
    unsafe {
        let Some(target) = GetProcAddress(module, name) else {
            return;
        };
        let target = target as *mut u8;
        let Some(length) = prologue(from_raw_parts(target, PROLOGUE_BYTES)) else {
            return;
        };
        let slot = allocate_near(module, SLOT_BYTES);
        if slot.is_null() {
            return;
        }
        let trampoline = slot.add(TRAMPOLINE_OFFSET);
        write_jump(slot, detour as usize);
        copy_nonoverlapping(target, trampoline, length);
        write_jump(trampoline.add(length), target.add(length) as usize);
        VirtualProtect(slot.cast(), SLOT_BYTES, PAGE_EXECUTE_READ, &mut protection);
        FlushInstructionCache(GetCurrentProcess(), slot.cast(), SLOT_BYTES);
        original.store(trampoline.cast(), Relaxed);
        let displacement = (slot as isize - target.add(JUMP_BYTES) as isize) as i32;
        VirtualProtect(
            target.cast(),
            JUMP_BYTES,
            PAGE_EXECUTE_READWRITE,
            &mut protection,
        );
        target.write(0xE9);
        target.add(1).cast::<i32>().write_unaligned(displacement);
        VirtualProtect(target.cast(), JUMP_BYTES, protection, &mut protection);
        FlushInstructionCache(GetCurrentProcess(), target.cast(), JUMP_BYTES);
    }
}

unsafe fn allocate_near(module: HMODULE, bytes: usize) -> *mut u8 {
    let mut info: SYSTEM_INFO = unsafe { zeroed() };
    unsafe { GetSystemInfo(&mut info) };
    let anchor = module as usize;
    let mut address = anchor.wrapping_sub(0x1000_0000);
    while address > anchor.wrapping_sub(0x7000_0000) {
        let memory = unsafe {
            VirtualAlloc(
                address as *const c_void,
                bytes,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        if !memory.is_null() {
            return memory.cast();
        }
        address = address.wrapping_sub(info.dwAllocationGranularity as usize);
    }
    null_mut()
}

unsafe fn write_jump(at: *mut u8, target: usize) {
    unsafe {
        at.cast::<[u8; 6]>().write([0xFF, 0x25, 0, 0, 0, 0]);
        at.add(6).cast::<usize>().write_unaligned(target);
    }
}

fn make_mac() -> [u8; 6] {
    let mut counter = 0;
    unsafe { QueryPerformanceCounter(&mut counter) };
    let mut state = counter as u64
        ^ (unsafe { GetCurrentProcessId() } as u64) << 32
        ^ unsafe { GetTickCount64() };
    let mut mac = [0; 6];
    for byte in &mut mac {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
    mac[0] = mac[0] & 0xfc | 0x02;
    mac
}

unsafe fn original<F: Copy>(slot: &AtomicPtr<c_void>) -> F {
    unsafe { transmute_copy(&slot.load(Relaxed)) }
}

unsafe fn is_vpn(name: *const u16, vpn: &[u8]) -> bool {
    let unit = |at| unsafe { name.add(at).read_unaligned() };
    (0..).take_while(|&at| unit(at) != 0).any(|start| {
        vpn.iter().enumerate().all(|(offset, letter)| {
            u8::try_from(unit(start + offset)).is_ok_and(|unit| unit.eq_ignore_ascii_case(letter))
        })
    })
}

unsafe fn vpn_ip() -> u32 {
    let list_adapters: ListAdapters = unsafe { original(&LIST_ADAPTERS) };
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = ADAPTER_BUFFER_BYTES;
    for _ in 0..ADAPTER_ATTEMPTS {
        let mut buffer = vec![0u8; size as usize];
        let list = buffer.as_mut_ptr().cast();
        match unsafe { list_adapters(AF_INET as u32, flags, null(), list, &mut size) } {
            ERROR_BUFFER_OVERFLOW => continue,
            NO_ERROR => return unsafe { first_vpn_address(list.cast()) },
            _ => return 0,
        }
    }
    0
}

unsafe fn first_vpn_address(list: *const Unaligned<IP_ADAPTER_ADDRESSES_LH>) -> u32 {
    let mut ip = 0;
    for vpn in VPN_NAMES {
        let mut adapter = list;
        unsafe {
            while ip == 0 && !adapter.is_null() {
                let unicast: *const Unaligned<IP_ADAPTER_UNICAST_ADDRESS_LH> =
                    (*adapter).0.FirstUnicastAddress.cast();
                if (*adapter).0.OperStatus == IfOperStatusUp
                    && !unicast.is_null()
                    && is_vpn((*adapter).0.FriendlyName, vpn)
                {
                    ip = ipv4((*unicast).0.Address.lpSockaddr).read_unaligned();
                }
                adapter = (*adapter).0.Next.cast();
            }
        }
    }
    ip
}

unsafe fn ipv4(address: *mut SOCKADDR) -> *mut u32 {
    unsafe { (&raw mut (*address.cast::<SOCKADDR_IN>()).sin_addr).cast() }
}

unsafe fn is_own_host(name: PCSTR) -> bool {
    if name.is_null() {
        return false;
    }
    let gethostname: GetHostName = unsafe { original(&GETHOSTNAME) };
    let name = unsafe { CStr::from_ptr(name.cast()) }.to_bytes();
    let mut host = [0; 256];
    !name.eq_ignore_ascii_case(b"localhost")
        && unsafe { gethostname(host.as_mut_ptr(), host.len() as i32) } == 0
        && CStr::from_bytes_until_nul(&host)
            .is_ok_and(|host| name.eq_ignore_ascii_case(host.to_bytes()))
}

unsafe extern "system" fn getaddrinfo_hook(
    node: PCSTR,
    service: PCSTR,
    hints: *const ADDRINFOA,
    result: *mut *mut ADDRINFOA,
) -> i32 {
    unsafe {
        let error = original::<GetAddrInfo>(&GETADDRINFO)(node, service, hints, result);
        let vpn = if error == 0 && is_own_host(node) {
            vpn_ip()
        } else {
            0
        };
        if vpn == 0 {
            return error;
        }
        let mut first: *mut u32 = null_mut();
        let mut entry: *const Unaligned<ADDRINFOA> = (*result).cast();
        while !entry.is_null() {
            let address = ipv4((*entry).0.ai_addr);
            let family = (*entry).0.ai_family;
            entry = (*entry).0.ai_next.cast();
            if family != AF_INET as i32 {
                continue;
            }
            if first.is_null() {
                first = address;
            } else if address.read_unaligned() == vpn {
                address.write_unaligned(first.read_unaligned());
                break;
            }
        }
        if !first.is_null() {
            first.write_unaligned(vpn);
        }
        error
    }
}

unsafe extern "system" fn gethostbyname_hook(name: PCSTR) -> *mut HOSTENT {
    unsafe {
        let host = original::<GetHostByName>(&GETHOSTBYNAME)(name);
        let entry: *const Unaligned<HOSTENT> = host.cast();
        if entry.is_null() || (*entry).0.h_addrtype != AF_INET as i16 {
            return host;
        }
        let mut slot = (*entry).0.h_addr_list;
        let first = slot.read_unaligned().cast::<u32>();
        let vpn = if !first.is_null() && is_own_host(name) {
            vpn_ip()
        } else {
            0
        };
        if vpn == 0 {
            return host;
        }
        loop {
            slot = slot.add(1);
            let address = slot.read_unaligned().cast::<u32>();
            if address.is_null() {
                break;
            }
            if address.read_unaligned() == vpn {
                address.write_unaligned(first.read_unaligned());
                break;
            }
        }
        first.write_unaligned(vpn);
        host
    }
}

unsafe extern "system" fn get_adapters_info_hook(
    info: *mut IP_ADAPTER_INFO,
    size: *mut u32,
) -> u32 {
    unsafe {
        let error = original::<GetAdaptersInfo>(&GET_ADAPTERS_INFO)(info, size);
        let mut adapter: *mut Unaligned<IP_ADAPTER_INFO> = if error == NO_ERROR {
            info.cast()
        } else {
            null_mut()
        };
        while !adapter.is_null() {
            if (*adapter).0.AddressLength as usize == MAC.len() {
                for (target, byte) in (*adapter).0.Address.iter_mut().zip(&MAC) {
                    *target = byte.load(Relaxed);
                }
            }
            adapter = (*adapter).0.Next.cast();
        }
        error
    }
}
