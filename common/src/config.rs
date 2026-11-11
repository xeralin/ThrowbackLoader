use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering::Relaxed};

use toml::de::DeTable;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
};
use windows_sys::core::PCWSTR;
use windows_sys::w;

use crate::fs::{File, WidePath};

pub const EMAIL: &CStr = c"user@throwback.tb";
pub const TICKET: &CStr = c"";
pub const LANGUAGE: &CStr = c"en-US";
pub const DEFAULT_ARGS: &str = "/belaunch /nologo";

const FILE: PCWSTR = w!("Config.toml");
const DEFAULT_USERNAME: &CStr = c"ThrowbackUser";

static USERNAME: AtomicPtr<c_char> = AtomicPtr::new(DEFAULT_USERNAME.as_ptr().cast_mut());
static USER_ID: AtomicPtr<c_char> = AtomicPtr::new(c"Throwback_Unknown".as_ptr().cast_mut());
static APP_ID: AtomicU32 = AtomicU32::new(0);

pub struct Config {
    pub username: Option<String>,
    pub user_id: Option<String>,
    pub args: Option<String>,
    pub autorun: Vec<String>,
}

impl Config {
    pub fn load() -> Option<Self> {
        let file = File::open(FILE).ok()?;
        let mut bytes = vec![0; file.size()? as usize];
        let read = file.read(&mut bytes)?;
        bytes.truncate(read as usize);
        let source = str::from_utf8(&bytes).ok()?;
        Self::parse(source).or_else(|| Self::parse(&source.replace('"', "'")))
    }

    fn parse(source: &str) -> Option<Self> {
        let table = DeTable::parse(source).ok()?.into_inner();
        let value = |section, key| {
            table
                .get(section)?
                .get_ref()
                .get(key)
                .map(|value| value.get_ref())
        };
        let text = |section, key| {
            value(section, key)?
                .as_str()
                .filter(|text| !text.is_empty())
                .map(String::from)
        };
        let autorun = value("Launch", "autorun").and_then(|autorun| autorun.as_array());
        Some(Self {
            username: text("Config", "username"),
            user_id: text("Config", "user_id"),
            args: text("Launch", "args"),
            autorun: autorun
                .into_iter()
                .flatten()
                .filter_map(|entry| entry.get_ref().as_str())
                .filter(|path| !path.is_empty())
                .map(String::from)
                .collect(),
        })
    }
}

pub fn initialize() {
    let directory = WidePath::current_dir();
    let folder = directory.file_name();
    if !folder.is_empty() {
        publish(&USER_ID, &format!("Throwback_{folder}"));
    }
    if directory.is_empty() || unsafe { GetFileAttributesW(FILE) } == INVALID_FILE_ATTRIBUTES {
        write_default();
        return;
    }
    let Some(config) = Config::load() else { return };
    if let Some(username) = config.username {
        publish(&USERNAME, &username);
    }
    if let Some(user_id) = config.user_id {
        publish(&USER_ID, &user_id);
    }
}

pub fn username() -> *const c_char {
    USERNAME.load(Relaxed)
}

pub fn user_id() -> *const c_char {
    USER_ID.load(Relaxed)
}

pub fn app_id() -> u32 {
    APP_ID.load(Relaxed)
}

pub fn set_app_id(app_id: u32) {
    APP_ID.store(app_id, Relaxed);
}

fn publish(slot: &AtomicPtr<c_char>, value: &str) {
    let mut bytes = Vec::from(value);
    bytes.push(0);
    slot.store(bytes.leak().as_mut_ptr().cast(), Relaxed);
}

fn write_default() {
    let Ok(file) = File::create(FILE, FILE_SHARE_READ | FILE_SHARE_WRITE) else {
        return;
    };
    file.write(
        format!(
            "[Config]\r\n\
             username = '{}' # Max 16 characters\r\n\
             user_id = ''\r\n\
             \r\n\
             [Launch]\r\n\
             args = '{DEFAULT_ARGS}'\r\n\
             autorun = []\r\n",
            DEFAULT_USERNAME.to_string_lossy()
        )
        .as_bytes(),
    );
}
