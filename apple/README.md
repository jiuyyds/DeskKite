# SteedDesk Apple 客户端

仓库根目录的 [DeskKite.xcodeproj](../DeskKite.xcodeproj) 包含两个共享方案。选择 `DeskKite macOS` 构建 [Mac 双向客户端](../mac/README.md)，选择 `DeskKite iOS` 构建 [iPhone 与 iPad 主控端](../ios/README.md)。最低系统版本为 macOS 14 和 iOS 17。

## 构建

需要完整 Xcode、Rust 稳定版和 Protocol Buffers 编译器 `protoc`。在 Apple 芯片的 Mac 上安装 Rust 后准备目标架构。已安装相应依赖时可跳过。

```sh
brew install protobuf
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
```

Xcode 会运行 [build-rust.sh](build-rust.sh)，从 [Mesh/Cargo.lock](Mesh/Cargo.lock) 构建静态库，首次构建需要联网获取依赖。macOS 默认构建当前机器架构。若要同时构建 Intel 架构，先运行 `rustup target add x86_64-apple-darwin`。使用 Intel 模拟器还需 `x86_64-apple-ios`。

从仓库根目录执行无签名编译验证，不安装应用。

```sh
xcodebuild -project DeskKite.xcodeproj -scheme 'DeskKite macOS' -configuration Debug \
  -destination 'platform=macOS' CODE_SIGNING_ALLOWED=NO build
xcodebuild -project DeskKite.xcodeproj -scheme 'DeskKite iOS' -configuration Debug \
  -sdk iphoneos -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO build
```

如需安装，在 Xcode 的 Signing & Capabilities 中为目标选择自己的开发团队和可用的 Bundle ID。为 Mac 更改签名或 Bundle ID 后，系统可能要求重新授权。

## 连接与权限

- `Shared/` 提供账号登录、注册、设备管理、心跳、临时配对和画质选择。`Bridge/` 通过 C 接口使用 [freedesk-core](../core/README.md) 的 API、地址分配、配对角色、链路探测和画质策略。选中「记住登录状态」时仅将刷新令牌放入系统钥匙串。
- `Mesh/` 固定使用与 Windows 同版本的 EasyTier 2.6.4，配合 smoltcp 在应用内传输虚拟网 TCP 流量。无需安装系统 VPN。主控端通过随机回环端口访问对端网关和串流服务。实际传输始终经过组网，虚拟网内网关端口为 48190，串流默认 48191。网络路由未建立时不会回退到局域网明文连接。
- `Viewer/` 处理 H.264、HEVC、键鼠、剪贴板及 Windows 的隐私屏和远程终端。画质「自动」按测速选择初始档位，未确认直连时保守选档，可在串流菜单手动切换。
- [Mac 共享剪贴板](../mac/README.md#共享剪贴板)支持 Mac 与 Windows 互控以及两台 Mac 互控。在两端开启后，新复制的文字和图片会直接同步到对方的系统剪贴板。Mac 主控也可选择手动收发，iPhone 和 iPad 继续使用手动收发。
- 临时配对会暂停账号网络。共享关闭、配对结束或到期后会断开临时连接。使用账号登录时会恢复账号网络，Mac 需手动重新开启共享。异常退出时服务端按配对有效期回收。
- 在远程工具栏选择文字识别，可识别整张画面或拖动框选区域。Vision 在本机处理截图，无需将画面上传到服务器。
- 当前界面为简体中文。Apple 端未包含 Windows 的文件剪贴板、游戏指针锁定、自动更新及虚拟显示器功能。

## 本地测试

```sh
./apple/test.sh
```

脚本在 macOS 运行公共核心、Windows IPC、Apple 桥接、EasyTier 节点互通、视频、输入、剪贴板及串流集成测试。剪贴板测试使用两个独立的命名剪贴板，验证双向自动同步、权限变化、手动模式和断开清理。使用合成视频和本机测试连接，无需真实账号、桌面录制或辅助功能授权。实际跨平台验收还应使用另一台运行 Windows 客户端的设备，分别验证同账号连接、六位码协助、画质调整、断开后撤销访问和配对过期。
