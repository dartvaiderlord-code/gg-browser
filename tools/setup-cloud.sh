#!/usr/bin/env bash
# Reproduce the Linux development and Windows cross-build setup without root.
set -euo pipefail
cd "$(dirname "$0")/.."
source tools/cloud-env.sh
tools_dir=/workspace/.gg-tools
mkdir -p "$tools_dir"
if [[ ! -x "$CARGO_HOME/bin/rustup" ]]; then
    (
        cd "$tools_dir"
        dist=https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu
        curl -fsSLO "$dist/rustup-init"
        curl -fsSLO "$dist/rustup-init.sha256"
        sha256sum -c rustup-init.sha256
        chmod +x rustup-init
        ./rustup-init -y --no-modify-path --profile minimal --default-toolchain none
    )
fi
# rust-toolchain.toml selects the toolchain for these commands.
rustup show active-toolchain
rustup component add rustfmt clippy
rustup target add x86_64-pc-windows-gnu
base="$tools_dir/mingw"
if ! command -v x86_64-w64-mingw32-gcc >/dev/null; then
    mkdir -p "$base/lists/partial" "$base/archives/partial" "$base/debs"
    printf '%s\n' 'deb [signed-by=/usr/share/keyrings/debian-archive-keyring.gpg] https://deb.debian.org/debian trixie main' > "$base/sources.list"
    opts=(-o "Dir::Etc::sourcelist=$base/sources.list" -o Dir::Etc::sourceparts=-
          -o "Dir::State::lists=$base/lists" -o "Dir::Cache::archives=$base/archives")
    (
        cd "$base/debs"
        apt-get "${opts[@]}" update
        apt-get "${opts[@]}" download gcc-mingw-w64-base gcc-mingw-w64-x86-64-posix \
            gcc-mingw-w64-x86-64-posix-runtime binutils-mingw-w64-x86-64 \
            mingw-w64-common mingw-w64-x86-64-dev
        for package in *.deb; do dpkg-deb -x "$package" "$base/root"; done
        ln -sf x86_64-w64-mingw32-gcc-posix "$base/root/usr/bin/x86_64-w64-mingw32-gcc"
    )
fi
cargo test --locked
cargo build --locked --release --target x86_64-pc-windows-gnu
# MinGW uses the SDK's redistributable loader; MSVC links that loader statically.
loader=$(cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-gnu |
    python3 -c 'import json, pathlib, sys; p = next(p for p in json.load(sys.stdin)["packages"] if p["name"] == "webview2-com-sys"); print(pathlib.Path(p["manifest_path"]).parent / "x64" / "WebView2Loader.dll")')
cp "$loader" target/x86_64-pc-windows-gnu/release/WebView2Loader.dll
