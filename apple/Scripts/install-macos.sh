#!/bin/bash
# 命令行和 Xcode 的“运行”共用此安装步骤。先验证完整副本，再退出并替换 SteedDesk。
set -euo pipefail
source_app="${1:?缺少 SteedDesk.app 构建路径}"
destination=/Applications/SteedDesk.app
identifier=men.xiaojiu.deskkite

if [[ -L "$destination" ]] || { [[ -e "$destination" ]] &&
    [[ "$(plutil -extract CFBundleIdentifier raw -o - "$destination/Contents/Info.plist")" != "$identifier" ]]; }; then
    echo "error: $destination 不是本项目的应用，已停止安装。" >&2
    exit 1
fi
[[ -x "$source_app/Contents/MacOS/SteedDesk" ]] || { echo "error: 缺少 SteedDesk 可执行文件。" >&2; exit 1; }
stage="$(mktemp -d /Applications/.SteedDesk.XXXXXXXX)"
trap 'rm -rf "$stage"' EXIT
ditto "$source_app" "$stage/SteedDesk.app"
codesign --verify --strict -R="identifier \"$identifier\"" "$stage/SteedDesk.app"

xcrun --sdk macosx swift - "$stage/SteedDesk.app" "$destination" "$identifier" <<'SWIFT'
import AppKit

let source = URL(fileURLWithPath: CommandLine.arguments[1])
let destination = URL(fileURLWithPath: CommandLine.arguments[2])
// 旧版 DeskKite 使用相同的 Bundle ID，仅退出 SteedDesk。
let apps = NSRunningApplication.runningApplications(withBundleIdentifier: CommandLine.arguments[3])
    .filter { $0.executableURL?.lastPathComponent == "SteedDesk" }
for app in apps { app.terminate() }
let deadline = Date().addingTimeInterval(10)
while apps.contains(where: { !$0.isTerminated }) {
    guard Date() < deadline else {
        fputs("error: SteedDesk 尚未退出，已取消本次更新。\n", stderr)
        exit(1)
    }
    RunLoop.current.run(until: Date().addingTimeInterval(0.1))
}
let files = FileManager.default
if files.fileExists(atPath: destination.path) {
    _ = try files.replaceItemAt(destination, withItemAt: source, options: .usingNewMetadataOnly)
} else {
    try files.moveItem(at: source, to: destination)
}
SWIFT
