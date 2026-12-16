#!/bin/bash
# Local integration and protocol checks. Run on macOS with Xcode and Rust.
set -euo pipefail
cd "$(dirname "$0")/../.."
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
if ! command -v cargo >/dev/null && [[ -x target/apple-toolchain/cargo/bin/cargo ]]; then
    export CARGO_HOME="$PWD/target/apple-toolchain/cargo"
    export RUSTUP_HOME="$PWD/target/apple-toolchain/rustup"
    export PATH="$CARGO_HOME/bin:$PATH"
fi
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
arch="$(uname -m)"
target="$(rustc -vV | awk '/^host:/ {print $2}')"
cargo test --locked -p freedesk-core -p freedesk-windows-ipc -p steeddesk-apple
cargo test --locked --manifest-path apple/Rust/Mesh/Cargo.toml --target "$target" --lib
cargo build --locked --manifest-path apple/Rust/Mesh/Cargo.toml --target "$target"
tests=target/apple-tests
mkdir -p "$tests"
bridge=(-import-objc-header apple/Rust/SteedDesk-Bridging-Header.h
        apple/Sources/Services/Core.swift apple/Sources/Services/LAN.swift
        "apple/Rust/Mesh/target/$target/debug/libsteeddesk_mesh.a" -framework SystemConfiguration
        -framework Security -liconv)
run_suite() {
    local suite="$1"
    shift
    xcrun swiftc -target "$arch-apple-macos14.0" -warnings-as-errors "$@" "apple/Tests/$suite.swift" -o "$tests/$suite"
    "$tests/$suite"
}
run_suite ClientTests "${bridge[@]}" apple/Sources/Viewer/ViewerSocket.swift
run_suite ViewerTests apple/Sources/Viewer/*.swift
run_suite BroadcastStateTests apple/Sources/Broadcast/BroadcastState.swift
run_suite BroadcastVideoTests "${bridge[@]}" apple/Sources/Viewer/*.swift apple/Sources/Host/*.swift \
    apple/Sources/Broadcast/BroadcastVideo.swift
for suite in HostTests ClipboardTests StreamingTests; do
    run_suite "$suite" "${bridge[@]}" apple/Sources/Viewer/*.swift apple/Sources/Host/*.swift
done
