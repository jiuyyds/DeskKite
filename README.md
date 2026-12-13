<div align="center">

<img src="app/src-tauri/icons/icon.png" width="96" height="96" alt="FreeDesk" />

<h1>FreeDesk</h1>

<p><strong>开源 · 无广告 · 免 PIN 码 · 原生超清低延迟的双向一体远程桌面客户端</strong></p>

[![Latest Release](https://img.shields.io/github/v/release/jiuyyds/FreeDesk?include_prereleases&style=flat-square&color=2563eb&label=Release)](https://github.com/jiuyyds/FreeDesk/releases/latest)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-orange?style=flat-square)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D4?style=flat-square&logo=windows)](https://github.com/jiuyyds/FreeDesk/releases/latest)
[![Engine](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Tauri%20v2-DEA584?style=flat-square&logo=rust)](Cargo.toml)
[![Streaming](https://img.shields.io/badge/Stream-DXGI%20%2B%20H.264%20MFT%20%2B%20WebCodecs-10B981?style=flat-square)](crates/freedesk-daemon/src/native_stream/mod.rs)
[![Mesh](https://img.shields.io/badge/Mesh-EasyTier%20P2P-6366F1?style=flat-square)](crates/freedesk-daemon/src/easytier.rs)
[![Languages](https://img.shields.io/badge/i18n-8%20Languages-EC4899?style=flat-square)](docs/i18n/README.en.md)
[![Downloads](https://img.shields.io/github/downloads/jiuyyds/FreeDesk/total?style=flat-square&color=16a34a&label=Downloads)](https://github.com/jiuyyds/FreeDesk/releases)

<p>
  <strong>简体中文</strong> ·
  <a href="docs/i18n/README.zh-TW.md">繁體中文</a> ·
  <a href="docs/i18n/README.en.md">English</a> ·
  <a href="docs/i18n/README.ja.md">日本語</a> ·
  <a href="docs/i18n/README.ko.md">한국어</a> ·
  <a href="docs/i18n/README.de.md">Deutsch</a> ·
  <a href="docs/i18n/README.fr.md">Français</a> ·
  <a href="docs/i18n/README.es.md">Español</a>
</p>

<p>
  <a href="#download">立即下载</a> ·
  <a href="#features">核心特性</a> ·
  <a href="#comparison">方案对比</a> ·
  <a href="#architecture">系统架构</a> ·
  <a href="#quickstart">快速上手</a> ·
  <a href="#build">源码编译</a> ·
  <a href="#selfhost">私有化部署</a> ·
  <a href="#roadmap">路线图</a>
</p>

</div>

---

**FreeDesk** 是一款面向个人开发者、远程办公与亲友技术协助场景打造的开源远程桌面工具。只需一个约 `30.7 MB` 的 Windows 安装包，即可同时获得**主控与被控双向一体**能力：内置纯 Rust 原生 H.264 推流引擎与 WebCodecs 硬件解码播放器、EasyTier P2P 加密虚拟组网与 Windows 系统服务驻留，无需安装第三方串流器、无需端口映射、无需手输 4 位 PIN 码，即可在锁屏、UAC 提权窗口与多网段环境下流畅远控。

> **为什么做 FreeDesk？** 传统商业远控往往伴随会员限速、广告弹窗或并发设备限制；而自建 Sunshine + Moonlight 需要折腾组网、证书与 4 位 PIN 配对。FreeDesk 将加密组网、服务保活与原生 H.264 零感串流封装在一个清爽的开源桌面客户端中。

---

<a id="features"></a>
## ✨ 核心特性

- **⚡ 原生零 PIN 码 H.264 串流引擎**
  - 被控端基于纯 Rust 实现 `DXGI Desktop Duplication`（自动回退 `GDI BitBlt`）与 `Windows Media Foundation H.264 MFT`（优先调用 NVIDIA / Intel / AMD GPU 异步或同步硬件编码器，低延迟 CBR、零 B 帧，并支持实时动态调节码率/帧率/分辨率）。
  - 主控端内置 Tauri v2 `WebCodecs` 硬件解码器与高精度 `SendInput` 键鼠注入，**无需安装任何外部串流软件或手输 PIN 码**。
- **🖥️ 主机原生分辨率自适应与双视口模式**
  - 自动匹配被控端原生桌面分辨率（支持 4K / 2K / 1080p / 720p），支持 **`1:1` 原尺寸** 与 **全屏自适应缩放** 一键切换。
  - 连前自动执行带宽与 RTT 探测，结合滞后防抖状态机在 4 个画质档位间平滑调度：
    - **原画 (`Ultra`)**：原生分辨率 @ 60fps，24 Mbps（需 P2P 直连，实测带宽 ≥ 28 Mbps，RTT ≤ 60 ms，丢包率 ≤ 0.5%）
    - **高清 (`High`)**：原生分辨率 @ 60fps，12 Mbps（实测带宽 ≥ 14 Mbps，RTT ≤ 100 ms，丢包率 ≤ 1.5%）
    - **均衡 (`Balanced`)**：1080p @ 30fps，6 Mbps（实测带宽 ≥ 7 Mbps，RTT ≤ 160 ms，丢包率 ≤ 3.0%）
    - **流畅保底 (`Smooth`)**：720p @ 30fps，2.5 Mbps（中继或弱网环境兜底）
- **🛡️ Windows 系统服务常驻（支持锁屏与 UAC 控制）**
  - 安装包自动注册 `FreeDeskService`（`LocalSystem` 权限）与交互式会话采集守护进程（Session-safe Capture Agent）。
  - 电脑重启停留在 Windows 登录/锁屏界面、或弹出管理员 UAC 确认框时依然稳定采集与操控；悬浮工具栏支持一键发送 `Ctrl + Alt + Del` 与快速锁屏。
- **🌐 EasyTier P2P 加密虚拟组网**
  - 内置 `EasyTier v2.6.4` Sidecar，同账号设备自动加入专属加密虚拟局域网，自动 NAT 打洞 P2P 直连，打洞失败时自动回退支持热更新的公共中继节点；实时展示在线状态、RTT 与直连/中继路由徽章。
- **🔑 双模式接入：同账号无人值守 & 一次性 6 位配对码**
  - **同账号无人值守**：支持邮箱验证码（OTP）或密码登录，开机自动上线，设备卡片一键「控制桌面」。
  - **一次性 6 位配对码（免登录可用）**：未登录或已登录均可生成 6 位无歧义配对码（剔除 `0/O/1/I/L`），单次有效（15 分钟过期），任一方断开或取消后服务端立即永久销毁配对码与临时虚拟网凭据。
- **🔒 隐私透明与控屏互斥保护**
  - **本地始终优先**：被控端本地键鼠随时可接手，屏幕角落常驻迷你提醒条并支持**一键立即断开**；主界面提供「允许本机被控制」总开关。
  - **控制互斥锁**：当本机正在被远程控制时，自动锁定发起对外控屏，防止嵌套套娃或控制冲突。
  - **零媒体云端中转**：Cloudflare Workers + D1 仅负责鉴权、设备元数据与配对信令，本地凭据采用 Windows DPAPI 加密保存，所有桌面视频流与键鼠指令均在端到端虚拟内网内传输。
- **🌍 8 国语言支持与 MiSans 排版**
  - 客户端界面与 NSIS 安装程序均完整支持 **简体中文、繁體中文、English、日本語、한국어、Deutsch、Français、Español**，内置小米 MiSans 字体呈现清晰现代的中文排版。

---

<a id="comparison"></a>
## 📊 方案对比

| 维度 | **FreeDesk** | 商业远控软件（免费版） | 手动搭建 Sunshine + Moonlight |
| :--- | :---: | :---: | :---: |
| **开源无广告 / 无会员限速** | ✅ GPL-3.0 完全开源 | ❌ 常有弹窗广告、限速/限画质 | ✅ 开源但需多组件分别维护 |
| **零配置体验** | ✅ 单安装包，免手输 PIN 与 IP | ✅ 简单易用 | ❌ 需手动装虚拟网卡、证书与配对 |
| **高帧率与硬件加速** | ✅ DXGI + H.264 MFT + WebCodecs | ⚠️ 免费版常限 30fps / 标清 | ✅ 最高 4K/120fps |
| **锁屏 / UAC 管理员界面控制** | ✅ `FreeDeskService` 系统服务支持 | ✅ 支持 | ⚠️ 需额外配置服务权限 |
| **无登录一次性临时远控** | ✅ 6 位配对码，断开即永久销毁 | ⚠️ 仍常需登录或受限于安全策略 | ❌ 不支持临时一次性虚拟网 |
| **可控与隐私透明** | ✅ 一键断开条、控制互斥、零视频过云 | ⚠️ 闭源客户端，流控规则不透明 | ✅ 私有部署可控 |

---

<a id="architecture"></a>
## 🏗️ 系统架构

FreeDesk 采用 **「轻量云端控制面 + 本地双进程守护架构 + 原生音视频推拉流引擎」** 设计：

```mermaid
flowchart TB
  subgraph Cloud["云端控制面 (Cloudflare Workers + D1)"]
    API["邮箱 OTP / 密码鉴权 · 设备注册 · 6 位临时配对 · 公共节点下发 (HTTPS)"]
  end

  subgraph Controller["主控端 (Windows 10/11 x64)"]
    CUI["Tauri v2 界面 + WebCodecs H.264 硬解 + 悬浮工具栏"]
    CD["freedesk-daemon (LocalSystem 系统服务)"]
    CET["EasyTier Sidecar (v2.6.4)"]
    CUI <-->|"Named Pipe 本地 IPC"| CD
    CD <-->|"本地 RPC"| CET
  end

  subgraph Host["被控端 (Windows 10/11 x64)"]
    HUI["Tauri v2 界面 + 右下角被控提醒条"]
    HD["freedesk-daemon (LocalSystem 系统服务)"]
    HCA["Capture Agent (DXGI / GDI + H.264 MFT + SendInput)"]
    HET["EasyTier Sidecar (v2.6.4)"]
    HUI <-->|"Named Pipe 本地 IPC"| HD
    HD <-->|"会话安全进程守护"| HCA
    HD <-->|"本地 RPC"| HET
  end

  Controller -.->|"低频控制信令 HTTPS (无画面流量)"| API
  Host -.->|"低频控制信令 HTTPS (无画面流量)"| API
  CET <==>|"P2P 打洞 / 中继加密虚拟内网 (EasyTier)"| HET
  CUI <==>|"H.264 视频流 + 键鼠输入包 (ws://虚拟IP:48191)"| HCA
```

---

<a id="download"></a>
## 📥 下载与安装

### 系统要求
- **操作系统**：Windows 10 / Windows 11（64 位 `x64`）
- **运行环境**：Windows 内置 Edge WebView2（Windows 11 默认已自带；Windows 10 若缺失，安装器会自动引导配置）
- **硬件编码（推荐）**：支持 H.264 Media Foundation 硬件编码的 NVIDIA / Intel / AMD 显卡（无硬编时自动回退软件编码）

### 安装包信息（最新构建：`v0.1.0`）
1. 前往 [GitHub Releases](https://github.com/jiuyyds/FreeDesk/releases/latest) 下载安装程序（或直接点击：[FreeDesk_0.1.0_x64-setup.exe](https://github.com/jiuyyds/FreeDesk/releases/latest/download/FreeDesk_0.1.0_x64-setup.exe)）。
2. 双击运行安装向导，选择安装语言（默认支持 8 种语言），在 UAC 弹窗中点击 **「是」**，安装器将自动完成主程序释放及 `FreeDeskService` 系统服务的注册与启动。

| 文件名 | 版本 | 大小 | SHA-256 校验值 |
| :--- | :---: | :---: | :--- |
| `FreeDesk_0.1.0_x64-setup.exe` | `v0.1.0` | `30.74 MB` (`32,232,719` bytes) | `1AFDA0BA144E7ACBE3E53EF109E0E79169285AE9B2A18ED8A018FF5F3687118D` |

---

<a id="quickstart"></a>
## 🚀 快速上手

### 方式一：同账号设备免密直连（适合自己或家人常用设备）
1. 在需要互控的两台电脑上分别安装并打开 **FreeDesk**。
2. 使用同一个邮箱完成登录（支持 **邮箱验证码一键注册/登录** 或 **密码登录**），确认本机设备名称。
3. 稍等几秒完成虚拟网接入后，在 **「我的设备」** 列表中即可看到在线设备及绿色状态灯。
4. 点击目标设备卡片上的 **「控制桌面」**，软件会自动测速选择最佳画质并在 1~2 秒内开启原生超清桌面控制；顶部隐藏悬浮栏支持切换 **原画 / 高清 / 均衡 / 流畅**、`1:1` 与全屏模式、发送 `Ctrl + Alt + Del`、快速锁屏或断开连接。

### 方式二：无登录 6 位配对码临时协助（适合一次性帮朋友修电脑）
1. 在登录页直接点击 **「无登录临时远控（6 位单次配对码）」**（已登录状态也可在左侧栏切换至 **「配对码远控」**）。
2. **被控端**：点击生成 **6 位配对码** 并告知对方。
3. **主控端**：输入对方提供的 6 位配对码，即自动建立专属临时加密通道并进入桌面控制。
4. **断开即销毁**：任意一方点击断开或退出后，本次配对码与临时虚拟网密钥立即从云端彻底销毁，旧配对码无法再次连接。

---

<a id="build"></a>
## 🛠️ 源码编译与目录结构

### 目录结构

```text
FreeDesk/
├── Cargo.toml                         # Rust Workspace 配置
├── LICENSE                            # GNU GPL-3.0-or-later 开源协议
├── app/                               # Tauri v2 桌面端 + React/TypeScript 前端
│   ├── src/                           # 8 国语言前端视图 (登录 / 设备 / 配对码 / 播放器 / 设置)
│   └── src-tauri/                     # Tauri Rust 宿主、IPC 桥接、NSIS 多语言安装钩子
├── crates/
│   ├── freedesk-core/                 # 核心共享模型、API 客户端、自适应画质状态机、IPC 协议
│   └── freedesk-daemon/               # Windows 系统服务守护进程 + EasyTier 调度 + 原生推流引擎
│       └── src/native_stream/         # DXGI/GDI 采集、H.264 MFT 编码、WebSocket 推流、SendInput 注入
├── server/                            # Cloudflare Workers + D1 云端控制面源码与数据库迁移脚本
├── scripts/                           # sidecar 拉取脚本与一键 NSIS 安装包构建脚本
└── docs/                              # PRD、架构设计文档与 8 国语言 README
```

### 从源码构建 Windows 安装包

**前置依赖**：
- [Rust](https://www.rust-lang.org/) 工具链（稳定版，建议 1.80+）
- [Node.js](https://nodejs.org/)（建议 20+）
- Windows 10/11 SDK 与 MSVC 构建工具（Visual Studio Build Tools）

**构建步骤（PowerShell）**：

```powershell
# 1. 克隆仓库
git clone https://github.com/jiuyyds/FreeDesk.git
cd FreeDesk

# 2. 安装前端依赖
cd app
npm install
cd ..

# 3. 拉取 EasyTier Sidecar 运行时并一键编译 freedesk-daemon + Tauri NSIS 安装包
.\scripts\build-installer.ps1
```

构建完成后，单文件安装包将生成在：`app\src-tauri\target\release\bundle\nsis\FreeDesk_0.1.0_x64-setup.exe`。

---

<a id="selfhost"></a>
## ☁️ 私有化部署云端控制面

FreeDesk 默认连接的控制面仅处理低频 HTTPS 信令，不经手任何桌面画面流量。你也可以在 5 分钟内免费将其部署到自己的 Cloudflare 账号（详细步骤见 [server/README.md](server/README.md)）：

```powershell
cd server
npm install
npx wrangler login
npx wrangler d1 create freedesk-db        # 将输出的 database_id 填入 server/wrangler.toml
npx wrangler secret put JWT_SECRET       # 设置高强度 JWT 密钥
npm run db:migrate:remote
npm run deploy
```

> 本地开发与自动化接口测试可运行 `npm run typecheck`、`npm run db:migrate:local`、`npm run dev` 及 `npm test`。

---

<a id="roadmap"></a>
## 🗺️ 开发路线图

- **V1（当前已完成核心闭环）**
  - [x] Cloudflare Workers + D1 账号（邮箱 OTP / 密码）、设备注册与公共节点热更新
  - [x] `freedesk-daemon` Windows `LocalSystem` 服务与交互式会话采集守护
  - [x] 原生 `DXGI / GDI + H.264 MFT` 零 PIN 推流与 `WebCodecs` 硬件解码
  - [x] EasyTier P2P 自动加密组网、连接前测速探测与 4 档画质滞后自适应切换
  - [x] 主机原生分辨率适配、`1:1`/全屏自动匹配、控制互斥与一次性 6 位配对码
  - [x] 8 国语言界面与 Windows NSIS 单文件安装包
- **V2（规划演进中）**
  - [ ] 远程音频采集与本地静音重定向
  - [ ] 无显示器状态自动创建与切换虚拟显示器（Virtual Display）
  - [ ] macOS 桌面客户端（主控与被控双向支持）
  - [ ] 剪贴板增强与双向文件拖拽传输
  - [ ] 应用内自动检测更新与隐私黑屏模式

---

## 🤝 参与贡献

欢迎提交 Issue 反馈问题、提出功能建议或发起 Pull Request！
1. Fork 本仓库并基于 `main` 创建特性分支（`git checkout -b feat/your-feature`）。
2. 提交前请确保代码通过 `cargo check --workspace` 与 `cd app && npm run build`。
3. 在 PR 描述中简要说明改动动机与本地验证方式。

---

## 🙏 致谢

- [Tauri](https://tauri.app/) — 轻量安全的跨平台桌面应用框架
- [EasyTier](https://github.com/EasyTier/EasyTier) — 高性能、易集成的去中心化 P2P 虚拟组网引擎
- [Cloudflare Workers & D1](https://workers.cloudflare.com/) — 零休眠全球边缘控制面基础设施
- [MiSans](https://hyperos.mi.com/font) — 清爽现代的多语言无衬线字体
- [windows-rs](https://github.com/microsoft/windows-rs) — Rust 原生 Windows DXGI / Media Foundation / Input API 绑定

---

## 📄 开源协议

本项目基于 **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](LICENSE)** 协议开源。
更多架构与产品细节请参阅：[产品需求文档 (PRD)](docs/PRD.md) · [技术架构设计](docs/ARCHITECTURE.md)。
