# SteedDesk 跨平台架构

## 仓库与分支

`main` 和各开发分支都保留 `core/`、`windows/`、`mac/`、`ios/`、`android/` 和 `linux/`。公共改动合入 `main` 后，各开发分支通过合并 `main` 获取更新。分支之间不会自动同步。客户端与它所引用的公共库可以由同一提交复现。

根 Cargo 工作区默认构建 [freedesk-core](../README.md)。Windows 守护服务和本地 IPC 库是显式选择的成员。Windows Tauri 应用保留独立工作区，通过路径引用同一份核心库和 IPC 库。其余平台目录保存接入说明，尚无客户端工程。

## 连接如何建立

1. 两端通过 `api::ApiClient` 登录同一账号或创建、加入临时配对。[服务端](../server/README.md) 管理设备、配对生命周期、网络凭据、公共节点、物理局域网候选地址（迁移 `0006_lan_ips.sql`）和更新清单。
2. 普通设备通过 `mesh` 生成稳定地址；临时网络由 `session` 指定被控端和主控端地址。各平台网络适配层负责加入和离开网络（Windows 由守护服务管理 EasyTier 进程），同时守护服务通过 `lan` 模块在 `UDP 48193` 广播并监听同网段设备。
3. 主控端调用 `connection::prepare_native_stream_with_candidates`，优先对物理内网 IP 并发进行短超时探测并校验 `device_id` / `pairing_code_tag`，命中则直接标记 `RouteKind::Lan` 并解锁 `LAN_ULTRA_TIER`（35~50 Mbps）；否则回退至虚拟网络 IP（默认端口 `48190` 探测与能力协商），读取实际串流端口。
4. 针对同一局域网下的不同账号或未登录设备，主控端可通过 `host_gateway`（仅放行物理内网与回环地址）发起 `/lan/request`，被控端弹窗同意后由 `lan::LanConsentManager` 签发一次性内存会话密钥并绑定到当前会话生命周期，断开即销毁。
5. 主控端与被控端通过直连物理局域网或虚拟网络建立 WebSocket 串流，默认端口为 `48191`。`protocol` 定义控制消息、视频和键鼠包。
6. 临时配对销毁后，`session::apply_pairing_status` 通知平台退出临时网络并恢复账号网络。延迟到达的其他配对码的状态不会清除当前配对。

## 平台边界

| 位置 | 平台职责 |
| --- | --- |
| [windows/app](../../windows/app) | Tauri、React、窗口与托盘、WebCodecs 播放、WinRT 离线 OCR 和键鼠事件转换 |
| [windows/clipboard](../../windows/clipboard) | Windows 双向剪贴板引擎（Win32 监听、DIB/PNG 无损编解码、文件分块同步） |
| [windows/ipc](../../windows/ipc) | 本机应用与守护服务之间的命名管道协议 |
| [windows/daemon](../../windows/daemon) | 服务生命周期、网络进程、网关、DXGI/GDI 采集、Media Foundation 编码、隐私屏防窥、远程终端和系统输入 |
| [mac](../../mac/README.md)、[ios](../../ios/README.md)、[android](../../android/README.md)、[linux](../../linux/README.md) | 对接各自的界面、权限、网络、音视频和输入接口 |

## 互通与验证

现有串流兼容 v0.2.1 消息格式，并在 `core/src/protocol` 中扩展了隐私屏控制（`set_privacy_screen` / `privacy_screen_state`）、独立 `/clipboard` 双向剪贴板通道与 `/terminal` 远程命令通道。视频包采用 14 字节小端头和 Annex B 负载，键值沿用现有虚拟键编码，各平台负责本机键值转换。协议扩展应兼容缺失的可选字段，并补充旧版报文测试。设备心跳按系统和处理器架构匹配更新，旧 Windows 客户端缺省架构按 x64 处理。

- 在仓库根目录运行 `cargo test --locked -p freedesk-core -p freedesk-windows-ipc` 验证公共协议、连接和 Windows 本地通信。
- 在 Windows 运行 `windows/scripts/build-installer.ps1` 构建目标平台并自动执行 `windows/scripts/verify-release.ps1` 校验。详见[构建步骤](../../README.md#build)。
- 服务端的本地 D1 初始化和 API 测试见[服务端说明](../server/README.md)。

早期 Moonlight / Apollo 方案存档于 [v1 技术设计](ARCHITECTURE-v1.md)。
