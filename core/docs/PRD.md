# SteedDesk — 产品需求总纲文档 (PRD v2.0)

> **版本**：v2.0（覆盖原 FreeDesk PRD v1.0，整合局域网直连、音视频串流、共享剪贴板、安全治理与多端演进架构）  
> **品牌说明**：产品现已定名为 **SteedDesk**（代码仓库核心库与服务名沿用 `freedesk-*`，Apple 工程方案名沿用 `DeskKite`）。  
> **文档结构**：由于 Windows、macOS、iOS/iPadOS、Linux 四大终端平台及云端控制面的系统权限模型、图形/输入底层架构与用户交互形态差异显著，本 PRD 采用 **「总纲 + 分端/服务端详细 PRD」** 的目录化组织方式。

---

## 📂 PRD 文档目录

| 文档 | 适用对象 | 核心定位与当前阶段 |
| :--- | :--- | :--- |
| **[总纲 PRD (本文档)](PRD.md)** | 全端通用 | 产品定位、核心架构、三大连接模式、统一协议、全端能力矩阵 |
| **[Windows 端 PRD](prd/windows.md)** | Windows 10 (1903+) / 11 `x64` | **首发旗舰双向端**（主控 + 被控，系统级无人值守、GPU 零拷贝、全套效率工具箱）✅ 已落地 |
| **[macOS 端 PRD](prd/macos.md)** | macOS 14+ (`arm64` / `x64`) | **原生双向端**（主控 + 被控，ScreenCaptureKit + VideoToolbox + 权限流 + 自动剪贴板）✅ 已落地 |
| **[iOS / iPadOS 端 PRD](prd/ios.md)** | iPhone & iPad (iOS/iPadOS 17+) | **原生移动主控端**（纯主控，触控手势体系、iPad 键鼠外设、Vision OCR）✅ 已落地 |
| **[Linux 端 PRD](prd/linux.md)** | 主流桌面与无头 Linux (`x64` / `arm64`) | **跨平台双向/无头端**（Wayland PipeWire / X11 双栈、VA-API/NVENC、systemd 守护）📋 规划中 |
| **[后台服务器端 PRD](prd/server.md)** | Cloudflare Workers + D1 + R2 + DO | **零视频中转云端控制面与运维管理后台**（鉴权、设备治理、配对、推送更新、Admin API）✅ 已落地，持续演进 |

---

## 1. 产品定位与核心原则

### 1.1 产品定位
**SteedDesk** 是一款面向开发者、远程办公用户、局域网多机协作与非技术亲友的**开源（GPL-3.0）、无广告、零视频中转 P2P / 局域网直连、高清低延迟**跨平台远程桌面系统。

### 1.2 核心设计原则
1. **零视频流量过云（隐私与带宽优先）**：云端控制面仅承载极低频的账号鉴权、设备心跳、配对信令与版本分发；所有桌面画面、音频、键鼠输入、剪贴板与远程终端数据均通过 **LAN Direct 物理局域网直连** 或 **EasyTier 端到端加密 P2P 虚拟网** 传输，绝不经商业中转限速或留存画面数据。
2. **零门槛上手**：彻底屏蔽虚拟网卡、IP 地址、端口转发、4 位 PIN 码、编码参数等技术细节；登录同一账号或输入 6 位一次性配对码即可在 1~2 秒内拉起高清画面。
3. **流畅优先于静态高码率**：通过连接前探测 + 连接中滞后防抖 ABR（自适应码率）状态机，在局域网释放 35~50 Mbps 超清低延迟，在跨网波动或受限中继时平滑降档，防止卡顿与音画滞后。
4. **透明可控、安全互斥**：被控端本地键鼠始终保有最高操作优先级；被控期间清晰提示并支持一键立即断开；单主机同时仅允许一个有效主控会话且支持控制互斥（被控期间禁止向外发起控制）。
5. **尊重各平台原生生态**：不强求所有平台用同一套壳强行对齐——共享 Rust 协议与连接核心（`freedesk-core`），在各平台采用最贴合操作系统的采集、编解码、输入、权限与 UI 交互方案。

---

## 2. 跨端共享架构与连接模式

### 2.1 系统整体架构
```mermaid
flowchart TB
  subgraph Cloud["云端控制面 (Cloudflare Workers + D1 + R2 + Durable Objects)"]
    API["账号鉴权 / 设备状态 / 6位配对 / 公共节点 / Admin API (HTTPS)"]
    HUB["UpdateHub (Hibernated WebSocket: 实时更新推送 & 设备吊销踢出)"]
  end

  subgraph Core["跨端共享核心 (freedesk-core)"]
    PROTO["统一协议栈: Video(HEVC/H.264) / Audio(PCM16/ADPCM) / Input / Clipboard / Terminal / Privacy"]
    CONN["连接协商: Happy Eyeballs LAN 探测 / EasyTier 虚拟网路由 / ABR 策略"]
  end

  subgraph Clients["终端矩阵"]
    WIN["Windows 双向端 (Tauri + LocalSystem Daemon)"]
    MAC["macOS 双向端 (SwiftUI + ScreenCaptureKit + 用户态 Mesh)"]
    IOS["iOS / iPadOS 主控端 (SwiftUI + UIKit 手势/外设 + 用户态 Mesh)"]
    LNX["Linux 双向/无头端 (Wayland/X11 + systemd Daemon)"]
  end

  Clients -.->|"低频控制信令 HTTPS / WS"| Cloud
  WIN <==>|"LAN Direct (48190/48191) 或 EasyTier P2P 加密隧道"| MAC
  IOS ==>|"EasyTier P2P 加密隧道 (纯主控)"| WIN
  IOS ==>|"EasyTier P2P 加密隧道 (纯主控)"| MAC
  LNX <==>|"LAN Direct 或 EasyTier P2P 加密隧道"| WIN
```

### 2.2 三大核心接入模式

| 模式 | 适用场景 | 鉴权与安全机制 | 链路策略 |
| :--- | :--- | :--- | :--- |
| **1. 同账号无人值守直连** | 个人多台设备、家人长期常用设备 | 邮箱 OTP 或密码登录，账号级 `mesh_secret` + `device_id` 双重校验，免弹窗直连 | 优先物理局域网 `LAN Direct`（450ms Happy Eyeballs 竞速），不可达无缝回退 EasyTier P2P / 公共中继 |
| **2. 局域网附近设备弹窗授权** | 同局域网内不同账号或未登录设备临时协作 | UDP `48193` 局域网发现，被控端置顶弹窗审批（45s TTL / 15s 拒接冷却），通过后签发 48 位一次性内存密钥，断开即销毁 | 仅限物理内网直连（网关严格拦截公网与 `10.144.x.x` 虚拟网段请求） |
| **3. 6 位一次性配对码协助** | 跨网/同网一次性帮朋友修电脑（支持无登录与已登录双入口） | 32 字符无歧义集（剔除 `0/O/1/I/L`），15 分钟有效期，单次加入防重入，任意一方断开即永久销毁临时密钥 | 建连时同步交换 `host_lan_ips` + `pairing_code_tag`，同局域网 1 秒内升级 LAN 直连，跨网走临时 EasyTier 虚拟网 |

### 2.3 账号与设备生命周期统一规范（最新需求）
1. **双轨登录与密码管理**：
   - 支持 **邮箱 6 位验证码（OTP）** 一键注册/登录，以及 **邮箱 + 密码** 登录/注册。
   - 通过 OTP 新创建的账号标记 `has_password = false`，可在「设置 → 账号安全」通过 OTP 验证首次设置密码；已设密码账号支持「旧密码修改密码」与「忘记密码（OTP 重置密码）」。
2. **设备唯一标识与防重入去重**：
   - 注册设备时上报平台稳定硬件指纹 `machine_id`（Windows 读取注册表 `MachineGuid`），同一账号同一物理机重装或重登自动复用原设备记录，避免设备列表出现大量幽灵重复设备。
3. **2 分钟心跳与显式下线同步**：
   - 在线设备以 **2 分钟**为周期上报心跳（携带最新 `virtual_ip`、`lan_ips`、`allow_remote`、`prefer_virtual_display`）；客户端退出登录或正常关闭时主动调用 `/offline` 同步离线状态。
4. **设备吊销实时踢出（Revocation Kick）**：
   - 用户在其他端或管理后台删除某台设备时，服务端除清理数据库记录与 Refresh Token 外，立即通过 `UpdateHub` WebSocket 向 `device:<id>` 发送 `device_revoked` 推送信令，目标客户端瞬时注销登录状态、终止被控服务并退出虚拟网。

---

## 3. 统一流媒体与扩展协议规范

所有平台严格遵循 `freedesk-core/src/protocol` 定义，保证跨平台无缝互控与向后兼容：

| 通道 / 端点 | 传输格式与核心规格 | 说明 |
| :--- | :--- | :--- |
| **主机网关 (`/probe/*`, `/host/capabilities`, `/lan/request*`)** | HTTP REST，默认端口 `48190` | 延迟探测、带宽测速、主机能力协商（分辨率/编码/支持特性）、局域网授权审批 |
| **主视频与输入通道 (`/stream`)** | WebSocket，默认端口 `48191`；视频包采用 14 字节小端头 + Annex B（HEVC / H.264） | 承载视频流、键鼠/滚轮/相对鼠标/组合键输入、心跳 RTT、ABR 动态调码率、隐私屏控制（`set_privacy_screen`） |
| **独立音频通道 (`/audio`)** | WebSocket，16 字节小端头（`kind=0x02`） | 48kHz 立体声，每包 10ms（480 帧）；LAN 默认无损 `PCM16`（1536 kbps），广域网默认 `IMA-ADPCM` 4:1（~384 kbps，0ms 算法延迟）；支持 `SetHostMute` 远程控制被控端静音 |
| **独立剪贴板通道 (`/clipboard`)** | WebSocket JSON + 二进制分块（`0x30` 图片 / `0x31` 文件块） | 文本 ≤4 MB、PNG 无损图片 ≤20 MB；文件/嵌套文件夹 256 KB 分块直传（≤50 MB & ≤500 项自动拉取，上限 4 GB / 10,000 项） |
| **独立远程终端通道 (`/terminal`)** | WebSocket JSON (`stdin` / `stdout` / `stderr` / `restart`) | 复用鉴权会话的轻量级交互式远程命令行（Windows 为 PowerShell，Linux 规划为 `$SHELL` PTY） |

### 统一五档画质与 ABR 自适应策略
连接前探测带宽与 RTT 选择初始档位；连接中满足 **3 次劣化降级、5 次稳定且冷却 30 秒逐级恢复** 的滞后防抖规则：

| 档位 ID | 展示名称 | 分辨率 / 帧率 | 初始码率 | ABR 上限 | 触发前提 |
| :--- | :--- | :--- | :---: | :---: | :--- |
| `lan` | **局域网超清** | 原生 @ 60fps | **35 Mbps** | **50 Mbps** | 命中 `RouteKind::Lan` · 带宽 ≥20 Mbps · RTT ≤20ms · 丢包 ≤0.5% |
| `ultra` | **原画** | 原生 @ 60fps | 16 Mbps | 16 Mbps | 必须直连（LAN/P2P）· 带宽 ≥20 Mbps · RTT ≤60ms · 丢包 ≤0.5% |
| `high` | **高清** | 原生 @ 60fps | 6 Mbps | 16 Mbps | 直连或高速中继 · 带宽 ≥8 Mbps · RTT ≤100ms · 丢包 ≤1.5% |
| `balanced` | **均衡** | 1080p @ 60fps | 3 Mbps | 16 Mbps | 带宽 ≥3.5 Mbps · RTT ≤160ms · 丢包 ≤2.5% |
| `smooth` | **流畅保底** | 720p @ 30fps | 1.2 Mbps | 16 Mbps | 弱网或受限中继兜底 |

---

## 4. 全平台能力对比矩阵

> 图例：✅ 已实现　🚧 部分实现/优化中　📋 规划中　❌ 平台限制或定位不支持

| 能力模块 | Windows | macOS | iOS / iPadOS | Linux | 备注 |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **主控端（发起控屏）** | ✅ | ✅ | ✅ | 📋 | iOS/iPadOS 专注纯主控 |
| **被控端（共享本机）** | ✅ | ✅ | ❌ | 📋 | iOS 系统不支持后台长时录屏与全局注入 |
| **登录 / 锁屏 / UAC 无人值守** | ✅ | ❌ | ❌ | 📋 | Windows 通过 `LocalSystem` 服务实现；macOS 仅用户态会话内有效 |
| **EasyTier P2P 虚拟组网** | ✅ (Sidecar) | ✅ (应用内用户态) | ✅ (应用内用户态) | 📋 (Daemon) | Apple 端通过 `smoltcp` 免系统 VPN 驱动 |
| **LAN Direct 物理局域网直连** | ✅ | 📋 | 📋 | 📋 | Windows 已实现 UDP 发现 + 弹窗授权 + 50M 直连；Apple 端当前全走加密 Mesh |
| **6 位一次性配对码** | ✅ | ✅ | ✅ | 📋 | 全端互通，断开即销毁 |
| **HEVC / H.264 硬件编解码** | ✅ (MFT + WebCodecs) | ✅ (VT + AVSB) | ✅ (AVSB 解码) | 📋 (VA-API/NVENC) | 支持自动回退 H.264 |
| **画质锐化增强** | ✅ (WebGL2 CAS) | ❌ | ❌ | 📋 | Windows 支持 自动/强力/关闭 三档 CAS |
| **远程音频 + 被控端静音** | ✅ (WASAPI + Worklet) | 📋 | 📋 | 📋 (PipeWire) | Windows 已打通 PCM16 / IMA-ADPCM + 静音守护 |
| **共享剪贴板（文字/图片）** | ✅ (自动双向) | ✅ (自动双向) | ✅ (手动收发) | 📋 (自动双向) | iOS 采用手动模式避免系统频繁粘贴弹窗 |
| **共享剪贴板（文件/文件夹）** | ✅ (分块直传) | ❌ | ❌ | 📋 | Windows 支持 ≤4GB 分块传输 |
| **防窥隐私黑屏（被控端）** | ✅ (主控+被控) | ✅ (仅主控 Win) | ✅ (仅主控 Win) | 📋 (受合成器限制) | Mac 被控端不提供隐私黑屏 |
| **内置远程终端** | ✅ (主控+被控) | ✅ (仅主控 Win) | ✅ (仅主控 Win) | 📋 (主控+被控) | Windows 被控为 PowerShell，Linux 规划为 PTY |
| **本地离线画面 OCR** | ✅ (WinRT OCR) | ✅ (Apple Vision) | ✅ (Apple Vision) | 📋 | 均在端侧离线识别，不上传图片 |
| **多显示器切换** | ✅ | 📋 (当前主屏) | ✅ (控制多屏主机) | 📋 | Mac 被控当前采集主显示器 |
| **游戏模式相对鼠标** | ✅ (Pointer Lock) | ❌ | ❌ | 📋 | 适用于 3D/FPS 游戏场景 |
| **虚拟显示器（无屏/关屏）** | 🚧 (偏好开关已就绪) | ❌ | ❌ | 📋 (`vkms`/dummy) | Windows 虚拟显示驱动深度集成持续完善 |
| **静默自动更新** | ✅ (R2 + DO 推送) | 📋 | ❌ (App Store/TF) | 📋 | Windows 支持 SHA-256 校验与 `.bak` 原子回滚 |
| **多语言国际化** | ✅ (8 国语言) | 🚧 (简体中文) | 🚧 (简体中文) | 📋 | Apple 端后续补齐多语言 |

---

## 5. 阅读指引

请点击上方目录进入对应平台的详细 PRD 文档，查阅各端具体的**技术路线选型、系统权限机制、详细功能规格、界面视图与交互流程、边界限制与后续演进路线**：

- 👉 [Windows 端详细 PRD](prd/windows.md)
- 👉 [macOS 端详细 PRD](prd/macos.md)
- 👉 [iOS / iPadOS 端详细 PRD](prd/ios.md)
- 👉 [Linux 端详细 PRD](prd/linux.md)
- 👉 [后台服务器端详细 PRD](prd/server.md)
