#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

cargo build --release --locked

out=target/x86_64-pc-windows-msvc/release
cp "${out}/uplay_r1_loader64.dll" "${out}/upc_r1_loader64.dll"
cp "${out}/upc_r2_loader64.dll" "${out}/uplay_r2_loader64.dll"

zip="target/ThrowbackLoader-$(cat VERSION).zip"
rm -f "${zip}"
zip -qjMM "${zip}" "${out}/uplay_r1_loader64.dll" "${out}/upc_r1_loader64.dll" "${out}/upc_r2_loader64.dll" \
    "${out}/uplay_r2_loader64.dll" "${out}/defaultargs.dll" "${out}/LaunchR6.exe" bundle/steam_api64.dll \
    bundle/Config.toml
