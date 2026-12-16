# SteedDesk for iPhone 和 iPad

打开 [apple/SteedDesk.xcodeproj](../SteedDesk.xcodeproj)，选择 `SteedDesk iOS` 方案。iPhone 与 iPad 共用同一客户端，最低支持 iOS / iPadOS 17。依赖、真机 SDK 编译和本地测试见 [Apple 客户端说明](../README.md)。

## 在 iPhone 和 iPad 之间共享屏幕

1. 共享方打开「临时协助 → 共享本机屏幕」，在系统面板确认共享。等待页面显示六位配对码，只把它告诉信任的人。
2. 观看方打开「临时协助」，输入六位码并点「连接设备」。两台设备都可以免登录使用。一次允许一人观看，画面不含音频，不开放远程输入、剪贴板或终端。
3. 共享方可切换到其他 App。通知等敏感信息也可能出现在画面上。点「停止共享」或从系统停止录屏即可结束。观看方断开、配对到期或直连中断也会结束共享。

默认优先局域网直连。局域网内的画面和认证信息以明文传输，请只在可信网络使用。跨网时，配对服务和公共节点协助交换连接信息与打洞，画面只通过设备之间的 P2P 通道传输。无法直连时不会改走中继，可以切换网络后重试。

## 签名和采集

使用 Xcode 27 或更高版本构建时，iOS 27 及以上使用 [ScreenCaptureKit 系统选择器和后台屏幕采集](https://developer.apple.com/documentation/screencapturekit/capturing-screen-content-on-ios)。较早系统使用 [ReplayKit 广播扩展](https://developer.apple.com/documentation/replaykit/rpbroadcastsamplehandler)。广播进程独立管理临时网络，主程序通过 App Group 显示配对码和发出停止请求。

签名时，`SteedDesk iOS` 和 `SteedDeskBroadcast` 需使用同一开发团队及 App Group。默认组为 `group.men.xiaojiu.deskkite`。更换标识时，请同步修改两份 entitlements 及 [BroadcastState.swift](../Sources/Broadcast/BroadcastState.swift) 中的组名，并确保扩展 Bundle ID 为主应用 ID 加 `.broadcast`。

## 连接电脑

- 使用邮箱验证码或密码登录后，在「我的设备」连接同账号的在线 Windows 或 Mac 电脑。临时协助可免登录输入对方的六位配对码。
- 允许本地网络访问后，同账号和配对码默认优先局域网直连。也可在「附近局域网设备」输入对方的局域网 IP，待对方同意后连接。直连使用明文传输，请仅在可信网络使用。
- 真机收发 UDP 广播需要 Apple 批准的[多播网络权限](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.networking.multicast)。签名描述文件包含此权限后，在 iOS 目标将 `CODE_SIGN_ENTITLEMENTS` 设为 [`Config/Multicast.entitlements`](../Config/Multicast.entitlements)。默认构建未申请该权限，仍可使用手动 IP 或服务端返回的地址直连。
- 紧凑屏幕使用标签栏，宽屏使用侧栏。在远程画面轻点为左键，长按或双指轻点为右键，单指拖拽，双指滚动，捏合缩放后可双指平移。
- 支持外接键盘、指针及工具栏组合键。屏幕键盘可输入英文和数字。发送中文可在远程工具栏连接剪贴板，再选择发送本机内容并在远端粘贴。
- iOS 作为观看端或电脑主控端时，应用进入后台会断开当前连接，临时会话会请求销毁配对码。
