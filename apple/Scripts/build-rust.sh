#!/bin/bash
# The Xcode targets share one static archive containing the API and EasyTier.
set -euo pipefail
cd "$SRCROOT"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
toolchain="$(dirname "$SRCROOT")/target/apple-toolchain"
if ! command -v cargo >/dev/null && [[ -x "$toolchain/cargo/bin/cargo" ]]; then
    export CARGO_HOME="$toolchain/cargo"
    export RUSTUP_HOME="$toolchain/rustup"
    export PATH="$CARGO_HOME/bin:$PATH"
fi
for tool in cargo protoc; do
    if ! command -v "$tool" >/dev/null; then
        echo "error: 请安装 $tool，参见 apple/README.md" >&2
        exit 1
    fi
done

profile=debug
if [[ "$CONFIGURATION" == Release ]]; then profile=release; fi
export CARGO_TARGET_DIR="$SRCROOT/Rust/Mesh/target"
# Prevent the Xcode SDK's host C flags from leaking into Rust build scripts.
unset CFLAGS CXXFLAGS CPPFLAGS LDFLAGS
archives=()
for arch in $ARCHS; do
    case "$PLATFORM_NAME-$arch" in
        macosx-arm64) target=aarch64-apple-darwin ;;
        macosx-x86_64) target=x86_64-apple-darwin ;;
        iphoneos-arm64) target=aarch64-apple-ios ;;
        iphonesimulator-arm64) target=aarch64-apple-ios-sim ;;
        iphonesimulator-x86_64) target=x86_64-apple-ios ;;
        *) echo "error: SteedDesk 不支持 $PLATFORM_NAME $arch" >&2; exit 1 ;;
    esac
    args=(build --locked --manifest-path Rust/Mesh/Cargo.toml --target "$target")
    if [[ "$profile" == release ]]; then args+=(--release); fi
    cargo "${args[@]}"
    archives+=("$CARGO_TARGET_DIR/$target/$profile/libsteeddesk_mesh.a")
done

out="$DERIVED_FILE_DIR/libsteeddesk_mesh.a"
if [[ ${#archives[@]} -gt 1 ]]; then
    xcrun lipo -create "${archives[@]}" -output "$out"
elif [[ ! -f "$out" || "${archives[0]}" -nt "$out" ]]; then
    cp -f "${archives[0]}" "$out"
fi
