<div align="center">

<img src="windows/app/src-tauri/icons/icon.png" width="96" height="96" alt="SteedDesk" />

<h1>SteedDesk</h1>

<p><strong>开源 · 零视频中转 P2P / 局域网直连 · 原生 HEVC / H.264 超清低延迟的双向一体远程桌面客户端</strong></p>

<p><em>Zero-relay P2P &amp; LAN-Direct remote desktop in ~30 MB — Native Rust HEVC/H.264, WebGL2 CAS, Shared Clipboard, Privacy Screen, Remote Terminal, WinRT OCR, no PIN, Lock-screen &amp; UAC ready.</em></p>

[![Latest Release](https://img.shields.io/github/v/release/jiuyyds/SteedDesk?include_prereleases&style=flat-square&color=2563eb&label=Release)](https://github.com/jiuyyds/SteedDesk/releases/latest)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-orange?style=flat-square)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D4?style=flat-square&logo=windows)](https://github.com/jiuyyds/SteedDesk/releases/latest)
[![Engine](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Tauri%20v2-DEA584?style=flat-square&logo=rust)](Cargo.toml)
[![Streaming](https://img.shields.io/badge/Stream-DXGI%20%2B%20HEVC%2FH.264%20MFT%20%2B%20WebGL2%20CAS-10B981?style=flat-square)](windows/daemon/src/native_stream/mod.rs)
[![Mesh](https://img.shields.io/badge/Mesh-EasyTier%20P2P%20%2B%20LAN%20Direct-6366F1?style=flat-square)](windows/daemon/src/easytier.rs)
[![Languages](https://img.shields.io/badge/i18n-8%20Languages-EC4899?style=flat-square)](core/docs/i18n/README.en.md)

<p>
  <strong>简体中文</strong> ·
  <a href="core/docs/i18n/README.zh-TW.md">繁體中文</a> ·
  <a href="core/docs/i18n/README.en.md">English</a> ·
  <a href="core/docs/i18n/README.ja.md">日本語</a> ·
  <a href="core/docs/i18n/README.ko.md">한국어</a> ·
  <a href="core/docs/i18n/README.de.md">Deutsch</a> ·
  <a href="core/docs/i18n/README.fr.md">Français</a> ·
  <a href="core/docs/i18n/README.es.md">Español</a>
</p>

<p>
  <a href="#advantages">突出优势</a> ·
  <a href="#compatibility">支持设备与分辨率</a> ·
  <a href="#comparison">方案对比</a> ·
  <a href="#roadmap">架构与技术路线</a> ·
  <a href="#download">下载安装</a> ·
  <a href="#quickstart">快速上手</a> ·
  <a href="#build">源码编译</a> ·
  <a href="#selfhost">私有部署</a>
</p>

</div>

---

> **多端支持**　[Windows](windows/) 和 [macOS](apple/Docs/macOS.md) 均支持主控与被控，[iPhone 和 iPad](apple/Docs/iOS.md) 可以控制电脑，也可以通过六位配对码互相共享屏幕，观看方无法控制对方设备。打开 [apple/SteedDesk.xcodeproj](apple/SteedDesk.xcodeproj) 从源码构建，详见 [Apple 端编译和使用说明](apple/README.md)。下文的安装包和功能对照以 Windows 版为准。

**SteedDesk**（原 DeskKite）是一款专为开发者、远程办公、局域网多机协作与亲友协助打造的开源 P2P 远程桌面工具。仅需一个约 **`30 MB`** 的单文件安装包，即同时内置**主控与被控双向一体**能力：

- **局域网直连 + 零视频中转 P2P**：同局域网设备支持 UDP 自动发现与毫秒级 **LAN Direct 直连**；跨网场景内置 `EasyTier` 去中心化虚拟组网，自动穿透 NAT 打洞实现端到端 **P2P 直连**。所有桌面画面视频流、键鼠控制、剪贴板与远程终端均在端到端链路中直传，云端控制面仅负责极低频的鉴权与信令交换（**零视频流量过云**）。
- **原生硬件编解码 + 全功能效率工具箱**：基于纯 Rust `DXGI Desktop Duplication` + `Media Foundation (HEVC / H.264 MFT)` 硬编，配合 `WebCodecs` 硬解与 `WebGL2 CAS` 锐化渲染，集成**双向共享剪贴板（文本 / 图片 / 文件与文件夹）**、**防窥隐私屏**、**远程终端**、**WinRT 画面 OCR 文字提取**、**游戏模式相对鼠标**与**多显示器切换**，无需另装 Sunshine/Moonlight、无需手输 4 位 PIN 码，开箱即可流畅远控锁屏与 UAC 提权界面。

---

<a id="advantages"></a>
## ✨ 核心突出优势

1. **🚀 局域网直连 + 真正零视频中转的 P2P 极速链路**
   - **LAN Direct 局域网直连**：同一局域网内自动发现附近在线设备，同账号设备直接走内网直连通道，非同账号设备也支持弹窗授权一键局域网直连，超低延迟、跑满内网带宽。
   - **EasyTier P2P 广域网穿透**：跨网同账号设备与临时配对会话均通过 `EasyTier` 自动组建端到端加密虚拟网并优先 P2P NAT 打洞直连，不经过商业中转服务器限速（仅在极端对称 NAT 下无缝回退公共中继保底）。
   - 控制面（Cloudflare Workers + D1）只处理登录鉴权、设备在线状态与一次性信令，**不触摸任何桌面画面与键鼠隐私数据**。

2. **⚡ HEVC (H.265) / H.264 双编码硬解 + WebGL2 CAS 锐化**
   - 推流端优先协商 **HEVC (`hev1`)** 硬件编码并自动兼容回退 **H.264 (`avc1`)**，支持 NVIDIA NVENC / Intel QSV / AMD VCN 异步与同步低延迟 MFT 编码器（低延迟 CBR、零 B 帧、动态调码率与分辨率）。
   - 拉流端集成 `WebCodecs` 硬件解码与自定义 **WebGL2 Contrast Adaptive Sharpening (CAS)** 着色器，提供「自动 / 强力 / 关闭」三档锐化，高分屏跨屏拖拽或轻微缩放下文字依然边缘清晰锐利。

3. **🧰 开箱即用的全功能远控工具箱**
   - **双向共享剪贴板**：基于 Win32 事件监听，零轮询实时同步**文本、截图图片（DIB ↔ PNG）以及多文件与嵌套文件夹**，分块直传、断点校验。
   - **隐私黑屏模式（防窥屏）**：远控办公电脑时一键遮蔽被控端物理屏幕，保护敏感画面隐私。
   - **内置远程终端**：无需切出桌面，直接通过远控加密通道打开交互式远程终端执行命令。
   - **WinRT 本地 OCR 识图**：在远控画面中直接调用 Windows 原生 WinRT OCR 引擎识别并复制屏幕文字。
   - **多显示器切换 & 游戏模式相对鼠标**：一键切换被控端多块物理显示器，游戏/3D 场景支持 Pointer Lock 相对鼠标输入。

4. **🛡️ 系统级常驻服务 + 动态托盘与静默热更新**
   - 安装时自动注册 `LocalSystem` 权限系统服务与会话安全采集代理（Session-safe Capture Agent），电脑重启停留在 Windows 登录/锁屏界面、或弹出管理员 UAC 提权弹窗时仍可稳定采集与键鼠操控。
   - **奔马动态状态托盘**：系统托盘图标随待机、连接中、推流传输状态自动切换骏马姿态，一目了然。
   - **静默自动更新与原子回滚**：通过 Cloudflare R2 + Durable Objects 实时推送更新，支持 SHA-256 校验与 `.bak` 原子回滚，更新失败自动无损恢复。

5. **🔑 三模式极速接入 + 阅后即焚安全控制**
   - **同账号无人值守**：邮箱验证码（OTP）或密码登录，开机自动上线，设备列表一键「控制桌面」，优先局域网直连并实时显示 P2P / LAN / 中继路由状态与 RTT 延迟。
   - **局域网附近设备直连**：无需复杂配置，自动发现同一局域网下的 SteedDesk 设备，经被控端弹窗确认即可直连。
   - **免登录 6 位一次性配对码**：临时帮朋友修电脑无需注册登录，生成剔除 `0/O/1/I/L` 易混字符的 6 位配对码；任意一方断开或取消后，服务端与本地立即销毁配对码及临时虚拟网密钥。
   - **本地优先与控制互斥**：被控端本地键鼠随时拥有最高优先权，屏幕常驻醒目提醒条支持**一键立即断开**；同时内置控制互斥锁，被控期间自动禁止对外发起控屏。

---

<a id="compatibility"></a>
## 🖥️ 支持设备与分辨率兼容矩阵

### 1. 支持的设备、系统与硬件编码

| 类别 | 当前支持状态 | 说明与建议 |
| :--- | :---: | :--- |
| **操作系统** | ✅ Windows 10 (1903+) / Windows 11 (`x64`) | 原生支持，Windows 11 自带 WebView2；Windows 10 缺失时安装向导自动引导配置 |
| **硬件编码加速** | ✅ NVIDIA / Intel / AMD GPU | 自动枚举 Media Foundation 硬件 MFT（优先 HEVC，自动回退 H.264），无硬编时自动回退软件编码 |
| **硬件解码渲染** | ✅ WebCodecs + WebGL2 | 主控端自动探测硬件 HEVC/H.264 解码能力，并由 WebGL2 CAS 着色器实时渲染 |
| **Apple 客户端** | macOS 14+ / iOS 17+ / iPadOS 17+ | [原生应用源码与功能范围](apple/README.md) |
| **跨平台规划** | Linux / Android | 已列入技术路线图 Phase 3（见下方技术路线） |

### 2. 分辨率、刷新率与高 DPI 适配

- **被控端采集与动态分辨率**：
  - 原生自适应采集 **4K (3840×2160)**、**2K/QHD (2560×1440)**、**1080p (1920×1080)**、**720p (1280×720)**，以及 **16:10 (`2560×1600` / `1920×1200`)**、**21:9 带鱼屏 (`3440×1440`)** 等任意非标准桌面分辨率。
  - 支持在远控顶部栏实时切换 **多显示器** 及 **原生分辨率 / 2K / 1080p / 720p**（仅显示低于被控端原始分辨率的档位），并支持无物理显示器时启用**虚拟显示器**偏好。
- **主控端视口与多 DPI 缩放兼容**：
  - **动态 DPI 感知**：支持 Windows **100% / 125% / 150% / 175% / 200%** 系统缩放；将远控窗口在不同 DPI 显示器之间拖拽时，自动监听 `devicePixelRatio` 变化并重算 WebGL2 物理像素画布与 CAS 锐化强度。
  - **双视口模式**：启动时智能检测主控端工作区尺寸——能放下则按 **`1:1` 物理像素**居中开窗，放不下则自动全屏自适应缩放（支持顶部胶囊热区呼出工具栏）。
  - **全尺寸 UI 响应式适配**：主界面与控制条针对 **720p / 1366×768 笔记本、半屏分屏（≥ 620px 宽）、1080p、2K 及 4K 屏**均做了自适应布局与窄屏控件折叠，不出现横向滚动条或按钮遮挡。

### 3. 四档智能自适应画质（ABR 状态机）

连接前自动探测端到端带宽与 RTT，连接中通过滞后防抖状态机（3 次劣化触发降级，5 次稳定且满足 30 秒冷却后逐级恢复）在 4 个档位间平滑调度：

| 档位 | 目标分辨率与帧率 | 目标码率 | 触发条件（需同时满足） |
| :--- | :--- | :---: | :--- |
| **原画 (`Ultra`)** | 被控端原生分辨率 @ **60fps** | `16 Mbps` | **必须 LAN / P2P 直连** · 实测带宽 ≥ 20 Mbps · RTT ≤ 60 ms · 丢包 ≤ 0.5% |
| **高清 (`High`)** | 被控端原生分辨率 @ **60fps** | `6 Mbps` | 直连或高速中继 · 实测带宽 ≥ 8 Mbps · RTT ≤ 100 ms · 丢包 ≤ 1.5% |
| **均衡 (`Balanced`)** | **1080p** @ **60fps** | `3 Mbps` | 实测带宽 ≥ 3.5 Mbps · RTT ≤ 160 ms · 丢包 ≤ 2.5% |
| **流畅保底 (`Smooth`)** | **720p** @ **30fps** | `1.2 Mbps` | 弱网或受限中继兜底 |

---

<a id="comparison"></a>
## 📊 方案对比

| 维度 | **SteedDesk** | 商业远控软件（免费版） | 手动搭建 Sunshine + Moonlight |
| :--- | :---: | :---: | :---: |
| **开源无广告 / 无会员限速** | ✅ GPL-3.0 完全开源 | ❌ 常有弹窗广告、限速/限画质 | ✅ 开源但需多组件分别维护 |
| **局域网直连 + P2P 零视频中转** | ✅ LAN Direct + 内置 EasyTier 自动打洞 | ⚠️ 免费版常强制走限速中继 | ⚠️ 需自行部署 Tailscale/ZeroTier/端口映射 |
| **零配置体验** | ✅ ~30 MB 单安装包，免手输 PIN 与 IP | ✅ 简单易用 | ❌ 需手动装虚拟网卡、证书与 4 位 PIN 配对 |
| **高帧率与硬件加速** | ✅ DXGI + HEVC/H.264 MFT + WebCodecs + CAS | ⚠️ 免费版常限 30fps / 标清 | ✅ 最高 4K/120fps |
| **剪贴板 / 隐私屏 / 终端 / OCR** | ✅ 全内置免费开放 | ⚠️ 多为付费会员功能 | ❌ 缺失 |
| **锁屏 / UAC 管理员界面控制** | ✅ `LocalSystem` 系统服务支持 | ✅ 支持 | ⚠️ 需额外配置服务权限 |
| **无登录一次性临时远控** | ✅ 6 位配对码，断开即永久销毁 | ⚠️ 仍常需登录或受限于安全策略 | ❌ 不支持临时一次性虚拟网 |
| **可控与隐私透明** | ✅ 一键断开条、控制互斥、零视频过云 | ⚠️ 闭源客户端，流控规则不透明 | ✅ 私有部署可控 |

---

<a id="roadmap"></a>
## 🏗️ 系统架构与技术路线

### 当前系统架构

SteedDesk 采用 **「轻量云端控制面 + 本地系统服务守护 + 局域网直连/P2P 组网 + 原生 GPU 推拉流引擎」** 架构：

```mermaid
flowchart TB
  subgraph Cloud["云端控制面 (Cloudflare Workers + D1 + R2 + Durable Objects)"]
    API["邮箱 OTP / 密码鉴权 · 设备注册 · 6 位临时配对 · 静默更新分发 (HTTPS，零画面流量)"]
  end

  subgraph Controller["主控端 (Windows 10/11 x64)"]
    CUI["Tauri v2 界面 + WebCodecs 硬解 + WebGL2 CAS + WinRT OCR + 远程终端"]
    CD["freedesk-daemon (LocalSystem 系统服务 + 剪贴板引擎 + LAN 发现)"]
    CET["EasyTier Sidecar (v2.6.4)"]
    CUI <-->|"Named Pipe 本地 IPC"| CD
    CD <-->|"本地 RPC"| CET
  end

  subgraph Host["被控端 (Windows 10/11 x64)"]
    HUI["Tauri v2 界面 + 奔马托盘 + 右下角一键断开条 + 局域网授权弹窗"]
    HD["freedesk-daemon (LocalSystem 系统服务 + 剪贴板引擎 + LAN 发现)"]
    HCA["Capture Agent (DXGI/GDI + HEVC/H.264 MFT + 隐私屏 + 终端 + SendInput)"]
    HET["EasyTier Sidecar (v2.6.4)"]
    HUI <-->|"Named Pipe 本地 IPC"| HD
    HD <-->|"会话安全进程守护"| HCA
    HD <-->|"本地 RPC"| HET
  end

  Controller -.->|"低频控制信令 HTTPS"| API
  Host -.->|"低频控制信令 HTTPS"| API
  CET <==>|"EasyTier P2P 加密隧道 / LAN Direct 局域网直连"| HET
  CUI <==>|"HEVC/H.264 视频流 + 键鼠输入 + 双向剪贴板 + 终端 (ws://IP:48191)"| HCA
```

### 技术路线（Roadmap）

- **Phase 1：P2P 零中转远控核心闭环（✅ 已完成）**
  - Cloudflare Workers + D1 无服务器控制面（OTP/密码鉴权、设备在线状态、一次性 6 位配对、公共中继节点热下发）
  - Windows `LocalSystem` 守护服务与会话安全采集代理（支持锁屏与 UAC 弹窗控制）
  - 纯 Rust `DXGI / GDI` 采集 + `Media Foundation HEVC/H.264 MFT` 硬件编码 + `WebCodecs` 硬解 + `WebGL2 CAS` 锐化
  - `EasyTier` P2P 虚拟组网、连接前探测与 4 档滞后防抖自适应码率状态机
  - 8 国语言响应式桌面端 UI、高 DPI 跨屏自适应与 NSIS 单文件安装包

- **Phase 2：日常远控完整体验增强（✅ 大部分已完成，持续打磨）**
  - ✅ 双向共享剪贴板（文本、截图图片、多文件与嵌套文件夹分块同步）
  - ✅ 局域网直连（LAN Direct UDP 发现、同网段直连优先与附近设备授权弹窗）
  - ✅ 隐私黑屏模式（被控端防窥）、内置远程终端与 WinRT 本地 OCR 文字识别
  - ✅ 多显示器实时切换、游戏模式相对鼠标与 Cloudflare 静默热更新（`.bak` 原子回滚）
  - 🚧 远程音频采集（WASAPI Loopback）与被控端可选静音重定向
  - 🚧 无物理显示器场景自动创建/管理虚拟显示器（Virtual Display Driver）

- **Phase 3：跨平台生态扩展（🚧 进行中）**
  - 已完成跨平台核心库 [core/](core/) 抽离与仓库目录重构
  - [macOS 双向客户端](apple/Docs/macOS.md)（ScreenCaptureKit + VideoToolbox）
  - [iPhone 与 iPad 客户端](apple/Docs/iOS.md)（电脑远控、仅观看屏幕共享）
  - Linux 客户端（Wayland PipeWire / X11 + VA-API / NVENC）
  - Android 移动主控端

- **Phase 4：进阶传输与极客能力（🔮 远期演进）**
  - AV1 硬件编码与 QUIC / UDP 自定义低延迟拥塞控制传输通道
  - 硬件光标分离渲染与游戏手柄透传（ViGEmBus）

---

<a id="download"></a>
## 📥 下载与安装

### 系统要求
- **操作系统**：Windows 10（1903 及以上）/ Windows 11（64 位 `x64`）
- **运行环境**：Windows 内置 Edge WebView2（Windows 11 默认自带；Windows 10 若缺失，安装器会自动引导配置）
- **硬件编解码（推荐）**：支持 HEVC / H.264 Media Foundation 硬件编码的 NVIDIA / Intel / AMD 显卡（无硬编时自动回退软件编码）

### 安装步骤
1. 前往 [GitHub Releases](https://github.com/jiuyyds/SteedDesk/releases/latest) 下载最新 `SteedDesk_*_x64-setup.exe` 安装包。
2. 双击运行安装向导，选择安装语言（支持 8 种语言），在 UAC 弹窗中点击 **「是」**，安装器将自动完成主程序释放及系统后台服务的注册与启动。

---

<a id="quickstart"></a>
## 🚀 快速上手

### 方式一：同账号设备免密直连（适合自己或家人常用设备）
1. 在需要互控的两台电脑上分别安装并打开 **SteedDesk**。
2. 使用同一个邮箱完成登录（支持 **邮箱验证码一键注册/登录** 或 **密码登录**），确认本机设备名称。
3. 稍等几秒完成组网后，在 **「我的设备」** 列表中即可看到在线设备及绿色脉动状态灯（同局域网自动优先 LAN 直连）。
4. 点击目标设备卡片上的 **「控制桌面」**，软件会自动测速选择最佳画质并在 1~2 秒内开启原生超清桌面控制；顶部栏支持切换 **CAS 锐化**、**多显示器**、**原生/2K/1080p/720p 分辨率**、**原画/高清/均衡/流畅**、**隐私屏**、**远程终端**、**OCR 识图**、**游戏模式相对鼠标**、**`1:1` 窗口**与全屏模式。

### 方式二：局域网附近设备直连（适合办公室/家庭内网多机协作）
1. 确保两台安装 **SteedDesk** 的电脑处于同一局域网。
2. 在主界面 **「附近局域网设备」** 面板中点击目标主机发起连接请求。
3. 被控端屏幕将弹出授权确认框，点击 **「同意」** 即可建立毫秒级局域网直连会话，无需外网中转。

### 方式三：无登录 6 位配对码临时协助（适合一次性帮朋友修电脑）
1. 在登录页直接点击 **「无登录临时远控（6 位单次配对码）」**（已登录状态也可在侧边栏切换至 **「配对码远控」**）。
2. **被控端**：点击生成 **6 位配对码** 并告知对方。
3. **主控端**：输入对方提供的 6 位配对码，即自动建立专属 P2P 加密通道并进入桌面控制。
4. **断开即销毁**：任意一方点击断开或退出后，本次配对码与临时虚拟网密钥立即彻底销毁，旧配对码无法再次连接。

---

<a id="build"></a>
## 🛠️ 源码编译与目录结构

### 目录结构

平台客户端直接引用 [公共核心库](core/README.md)，服务端在 [core/server](core/server/README.md) 独立部署。Apple 端的 Xcode 方案、Rust 依赖和无签名编译命令见 [apple/README.md](apple/README.md)。[Android](android/README.md) 和 [Linux](linux/README.md) 已预留接入目录。

```text
SteedDesk/
├── Cargo.toml                         # Rust Workspace 配置
├── LICENSE                            # GNU GPL-3.0-or-later 开源协议
├── core/
│   ├── src/                           # freedesk-core 共享模型、API 客户端、LAN 策略、自适应画质与串流协议
│   ├── server/                        # Cloudflare Workers + D1 + R2 + Durable Objects 云端控制面与迁移脚本
│   ├── docs/                          # 产品需求、架构设计与多语言 README
│   └── poc/                           # 技术验证脚本
├── windows/
│   ├── app/                           # Tauri v2 桌面端
│   │   ├── src/                       # React/TypeScript 界面、串流播放器、局域网面板与终端 UI
│   │   └── src-tauri/                 # 独立 Rust 工作区、IPC 桥接、WinRT OCR、动态托盘与 NSIS 钩子
│   ├── clipboard/                     # Windows 双向共享剪贴板引擎（文本 / DIB↔PNG / 文件与文件夹）
│   ├── daemon/                        # Windows 系统服务、LAN 发现、EasyTier 调度、静默更新与原生推流引擎
│   │   └── src/native_stream/         # DXGI/GDI 采集、HEVC/H.264 MFT 编码、隐私屏、远程终端与输入注入
│   ├── ipc/                           # Windows 应用与系统服务的本地通信协议
│   ├── scripts/                       # 运行时下载、安装包构建、发布校验与显示器检测脚本
│   └── runtime/                       # 脚本下载的 EasyTier 运行时
├── apple/                             # SwiftUI、原生播放器、Rust 桥接、EasyTier 与测试
│   ├── SteedDesk.xcodeproj/           # macOS 和 iOS 共享 Xcode 工程
│   ├── Sources/Host/                  # Mac 屏幕共享、编码、键鼠及权限
│   └── Resources/Assets.xcassets/     # iPhone 与 iPad 应用资源
├── android/                           # Android（预留）
└── linux/                             # Linux（预留）
```

根工作区默认构建 `freedesk-core`。在仓库根目录运行 `cargo test -p freedesk-core` 可验证共享核心。在 Windows 上单独构建守护进程可运行 `cargo build --release -p freedesk-daemon --bin freedesk-daemon`，产物为 `target\release\freedesk-daemon.exe`。

### 首次拉取源码

仓库保留源码、构建脚本、`Cargo.lock` 和 `package-lock.json`。每台机器按目标平台安装依赖并编译。根目录和 Tauri 工程中的 `target/`、前端的 `node_modules/`、`dist/`、打包临时资源和本地凭据由 [Git 忽略规则](.gitignore) 排除。

只开发公共库时，在仓库根目录执行 `cargo build --locked` 即可。构建 Windows 客户端时按下方步骤执行，打包脚本会自动下载 EasyTier 并准备运行时资源。服务端开发步骤见 [core/server](core/server/README.md)。

### 从源码构建 Windows 安装包

**前置依赖**：
- [Rust](https://www.rust-lang.org/) 工具链（稳定版，建议 1.80+）
- [Node.js](https://nodejs.org/)（建议 20+）
- Windows 10/11 SDK 与 MSVC 构建工具（Visual Studio Build Tools）

**构建步骤（PowerShell）**：

```powershell
# 1. 克隆仓库
git clone https://github.com/jiuyyds/SteedDesk.git
Set-Location SteedDesk

# 2. 安装前端依赖
npm --prefix windows/app ci

# 3. 拉取 EasyTier Sidecar 运行时并一键编译后台服务 + Tauri NSIS 安装包
.\windows\scripts\build-installer.ps1
```

构建完成后，单文件安装包将生成在 `windows\app\src-tauri\target\release\bundle\nsis\` 目录下。

---

<a id="selfhost"></a>
## ☁️ 私有化部署云端控制面

SteedDesk 默认连接的控制面仅处理低频 HTTPS 信令，不经手任何桌面画面流量。你也可以在 5 分钟内免费将其部署到自己的 Cloudflare 账号（详细步骤见 [core/server/README.md](core/server/README.md)）：

```powershell
Set-Location core/server
npm install
npx wrangler login
npx wrangler d1 create freedesk-db        # 将输出的 database_id 填入 core/server/wrangler.toml
npx wrangler secret put JWT_SECRET       # 设置高强度 JWT 密钥
npm run db:migrate:remote
npm run deploy
```

> 本地开发与自动化接口测试可运行 `npm run typecheck`、`npm run db:migrate:local`、`npm run dev` 及 `npm test`。

---

## 🤝 参与贡献

欢迎提交 Issue 反馈问题、提出功能建议或发起 Pull Request！
1. Fork 本仓库并基于 `main` 创建特性分支（`git checkout -b feat/your-feature`）。
2. 提交前请运行 `cargo test -p freedesk-core`。修改 Windows 客户端时，请在 Windows 上额外运行 `cargo check --workspace` 与 `npm --prefix windows/app run build`。
3. 在 PR 描述中简要说明改动动机与本地验证方式。

---

## 🙏 致谢

- [Tauri](https://tauri.app/) — 轻量安全的跨平台桌面应用框架
- [EasyTier](https://github.com/EasyTier/EasyTier) — 高性能、易集成的去中心化 P2P 虚拟组网引擎
- [Cloudflare Workers & D1 & R2](https://workers.cloudflare.com/) — 零休眠全球边缘控制面与分发基础设施
- [MiSans](https://hyperos.mi.com/font) — 清爽现代的多语言无衬线字体
- [windows-rs](https://github.com/microsoft/windows-rs) — Rust 原生 Windows DXGI / Media Foundation / WinRT / Input API 绑定

---

## 📄 开源协议

本项目基于 **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](LICENSE)** 协议开源。
更多架构与产品细节请参阅：[产品需求文档 (PRD)](core/docs/PRD.md) · [技术架构设计](core/docs/ARCHITECTURE.md) · [局域网直连 PRD](core/docs/PRD-LAN-Direct.md)。
