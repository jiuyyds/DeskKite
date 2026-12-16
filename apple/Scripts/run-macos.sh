#!/bin/bash
# 构建本机架构，安装成功后只启动「应用程序」中的新版。
set -euo pipefail
cd "$(dirname "$0")/../.."
derived="$PWD/target/dd-macosx"
xcodebuild -quiet -project apple/SteedDesk.xcodeproj -scheme 'SteedDesk macOS' \
    -configuration Release -sdk macosx -destination "platform=macOS,arch=$(uname -m)" \
    -derivedDataPath "$derived" ONLY_ACTIVE_ARCH=YES \
    CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY=- CODE_SIGNING_ALLOWED=YES build
./apple/Scripts/install-macos.sh "$derived/Build/Products/Release/SteedDesk.app"
open -n /Applications/SteedDesk.app
