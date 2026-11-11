use std::env;
use std::fs;
use std::path::Path;

const RT_VERSION: u16 = 16;
const LANGUAGE_EN_US: u16 = 0x0409;
const CODEPAGE_UNICODE: u16 = 1200;

fn main() {
    println!("cargo:rerun-if-changed=../VERSION");
    let text = fs::read_to_string("../VERSION").expect("VERSION is missing");
    let text = text.trim();
    let parts: Vec<u32> = text
        .split('.')
        .map(|part| part.parse().expect("bad VERSION"))
        .collect();
    let [major, minor, patch] = parts[..] else {
        panic!("VERSION needs three parts")
    };

    let mut fixed = Vec::new();
    for value in [
        0xFEEF04BD,
        0x00010000,
        major << 16 | minor,
        patch << 16,
        major << 16 | minor,
        patch << 16,
        0,
        0,
        0x00040004,
        0x1,
        0,
        0,
        0,
    ] {
        fixed.extend(u32::to_le_bytes(value));
    }

    let strings = [
        string("ProductName", "ThrowbackLoader"),
        string("FileVersion", text),
        string("ProductVersion", text),
    ];
    let translation = [LANGUAGE_EN_US.to_le_bytes(), CODEPAGE_UNICODE.to_le_bytes()].concat();
    let info = block(
        "VS_VERSION_INFO",
        &fixed,
        fixed.len(),
        false,
        &[
            block(
                "StringFileInfo",
                &[],
                0,
                true,
                &[block("040904B0", &[], 0, true, &strings)],
            ),
            block(
                "VarFileInfo",
                &[],
                0,
                true,
                &[block(
                    "Translation",
                    &translation,
                    translation.len(),
                    false,
                    &[],
                )],
            ),
        ],
    );

    let mut resource = entry(0, 0, 0, &[]);
    resource.extend(entry(RT_VERSION, 1, LANGUAGE_EN_US, &info));
    let path = Path::new(&env::var("OUT_DIR").unwrap()).join("version.res");
    fs::write(&path, resource).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn align(bytes: &mut Vec<u8>) {
    bytes.resize(bytes.len().next_multiple_of(4), 0);
}

fn string(key: &str, value: &str) -> Vec<u8> {
    let value = wide(value);
    block(key, &value, value.len() / 2, true, &[])
}

fn block(
    key: &str,
    value: &[u8],
    value_length: usize,
    text: bool,
    children: &[Vec<u8>],
) -> Vec<u8> {
    let mut bytes = vec![0; 6];
    bytes.extend(wide(key));
    align(&mut bytes);
    bytes.extend(value);
    for child in children {
        align(&mut bytes);
        bytes.extend(child);
    }
    let header = [bytes.len() as u16, value_length as u16, text as u16];
    bytes[..6].copy_from_slice(&header.map(u16::to_le_bytes).concat());
    bytes
}

fn entry(kind: u16, name: u16, language: u16, data: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(u32::to_le_bytes(data.len() as u32));
    bytes.extend(u32::to_le_bytes(32));
    for value in [0xFFFF, kind, 0xFFFF, name, 0, 0, 0, language, 0, 0, 0, 0] {
        bytes.extend(u16::to_le_bytes(value));
    }
    bytes.extend(data);
    align(&mut bytes);
    bytes
}
