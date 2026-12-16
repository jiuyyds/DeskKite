# SteedDesk Apple 客户端

macOS 和 iOS 共用一个 Xcode 工程 [apple/SteedDesk.xcodeproj](SteedDesk.xcodeproj)。选择 `SteedDesk macOS` 方案构建 [Mac 双向客户端](Docs/macOS.md)，选择 `SteedDesk iOS` 方案构建 [iPhone 与 iPad 客户端及广播扩展](Docs/iOS.md)。最低系统版本为 macOS 14 和 iOS 17。

## 目录导览

- [Sources/](Sources/) 包含应用入口与状态、服务、界面、[Mac 被控端](Sources/Host/)和[远程查看器](Sources/Viewer/)。
- [Rust/](Rust/) 包含[桥接库](Rust/Bridge/)、[组网库](Rust/Mesh/)和 Swift 桥接头文件。
- [Config/](Config/) 存放平台配置和权限声明，[Resources/](Resources/) 存放应用资源。
- [Scripts/](Scripts/) 提供构建、安装和测试脚本。[Tests/](Tests/) 存放 Swift 测试，[Docs/](Docs/) 存放各平台使用说明。

## 构建

需要完整 Xcode、Rust 稳定版和 Protocol Buffers 编译器 `protoc`。在 Apple 芯片的 Mac 上安装 Rust 后准备目标架构。已安装相应依赖时可跳过。

```sh
brew install protobuf
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
```

Xcode 会运行 [Scripts/build-rust.sh](Scripts/build-rust.sh)，从 [Rust/Mesh/Cargo.lock](Rust/Mesh/Cargo.lock) 构建静态库，首次构建需要联网获取依赖。macOS 默认构建当前机器架构。若要同时构建 Intel 架构，先运行 `rustup target add x86_64-apple-darwin`。使用 Intel 模拟器还需 `x86_64-apple-ios`。

从仓库根目录执行无签名编译验证，不安装应用。

```sh
xcodebuild -project apple/SteedDesk.xcodeproj -scheme 'SteedDesk macOS' -configuration Debug \
  -destination 'platform=macOS' CODE_SIGNING_ALLOWED=NO build
xcodebuild -project apple/SteedDesk.xcodeproj -scheme 'SteedDesk iOS' -configuration Debug \
  -sdk iphoneos -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO build
```

如需安装，在 Xcode 的 Signing & Capabilities 中为目标选择自己的开发团队和可用的 Bundle ID。为 Mac 更改签名或 Bundle ID 后，系统可能要求重新授权。

## 连接与权限

- [iPhone 和 iPad 之间的屏幕共享](Docs/iOS.md)使用六位配对码。共享方需要在系统面板确认，观看方只能看画面。画面优先走局域网，跨网仅允许 P2P 直连，禁止中继。发屏端使用[独立的临时网络](Sources/Broadcast/)。
- [Sources/App](Sources/App/)、[Sources/Services](Sources/Services/) 和 [Sources/Views](Sources/Views/) 提供账号登录、注册、设备管理、心跳、临时配对和画质选择。[Rust/Bridge](Rust/Bridge/) 通过 C 接口使用 [freedesk-core](../core/README.md) 的 API、地址分配、配对角色、链路探测和画质策略。选中「记住登录状态」时仅将刷新令牌放入系统钥匙串。
- Windows 和 Mac 可以在同一局域网内互相控制，iPhone 和 iPad 可以控制两者。同账号和配对码默认优先直连，直连不可达时通过 EasyTier 2.6.4 和 smoltcp 转发到回环端口。对方明确拒绝或未开启远控时停止连接。跨账号临时授权只允许局域网连接。
- 局域网发现使用 UDP 48193，网关和串流默认使用 TCP 48190 和 48191。Apple 端仅使用物理网卡所在的 IPv4 私网子网，排除虚拟网段 `10.144.0.0/16`。局域网协议以明文传送认证信息、画面和剪贴板内容，请只在可信网络中使用。可在「设置 → 远程桌面」关闭发起连接时的局域网优先选项。
- [Sources/Viewer](Sources/Viewer/) 处理 H.264、HEVC、键鼠、剪贴板及 Windows 的隐私屏和远程终端。画质「自动」按测速选择初始档位，未确认直连时保守选档，可在串流菜单手动切换。
- [Mac 共享剪贴板](Docs/macOS.md#共享剪贴板)支持 Mac 与 Windows 互控以及两台 Mac 互控。Mac 远控连接后自动双向同步新复制的文字和图片，仅观看模式下禁用。iPhone 和 iPad 继续使用手动收发。
- 加入临时配对或在 Mac 上创建配对会暂停账号网络。共享关闭、配对结束或到期后会断开临时连接。使用账号登录时会恢复账号网络，Mac 需手动重新开启共享。异常退出时服务端按配对有效期回收。
- 在远程工具栏选择文字识别，可识别整张画面或拖动框选区域。Vision 在本机处理截图，无需将画面上传到服务器。
- 当前界面为简体中文。Apple 端未包含 Windows 的文件剪贴板、游戏指针锁定、自动更新及虚拟显示器功能。

## 本地测试

```sh
./apple/Scripts/test.sh
```

脚本在 macOS 运行公共核心、Windows IPC、Apple 桥接、EasyTier 节点互通、视频、输入、剪贴板及串流集成测试。剪贴板测试使用两个独立的命名剪贴板，验证双向自动同步、仅观看限制、旧版兼容和断开清理。使用合成视频和本机测试连接，无需真实账号、桌面录制或辅助功能授权。实际跨平台验收还应使用另一台运行 Windows 客户端的设备，分别验证同账号连接、六位码协助、画质调整、断开后撤销访问和配对过期。
