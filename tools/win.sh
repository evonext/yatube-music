#!/bin/bash
# Exe для Windows x64 с Linux. Skia собрана с динамической CRT, поэтому рядом с exe
# кладутся vcruntime140.dll, vcruntime140_1.dll и msvcp140.dll: ставить VC++ не нужно.
# Нужны cargo-xwin и принятая лицензия Microsoft (XWIN_ACCEPT_LICENSE=1).
set -e
cd "$(dirname "$0")/.."
cargo xwin build --release --target x86_64-pc-windows-msvc
ls -la "${CARGO_TARGET_DIR:-target}"/x86_64-pc-windows-msvc/release/yamusic-rs.exe
