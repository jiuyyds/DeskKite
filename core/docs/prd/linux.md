# SteedDesk — Linux 端产品需求文档 (PRD)

> **所属目录**：[总纲 PRD](../PRD.md) › Linux 端  
> **目标平台**：主流桌面与服务器 Linux（Ubuntu 22.04/24.04 LTS、Debian 12+、Fedora 39+、Arch Linux），架构支持 `x86_64` 与 `arm64`  
> **角色定位**：**跨平台双向桌面端 + 极客无头（Headless）服务器被控端**  
> **当前状态**：📋 架构预留与规划阶段（仓库已创建 `linux/` 目录，核心协议与网络逻辑复用 `core/` 中的 `freedesk-core`）

---

## 1. 平台定位与核心挑战

Linux 桌面生态高度碎片化（Wayland vs X11、多款合成器 GNOME Mutter / KDE KWin / Sway / Hyprland、多套音频与打包格式），同时 Linux 用户中存在大量**开发者工作站**与**无物理显示器的服务器/开发机（Headless）**场景。

因此 Linux 端的产品设计必须遵循两条核心原则：
1. **桌面与无头双形态解耦**：将核心网络、采集、编解码、输入与远程终端下沉为独立无 UI 守护进程 **`freedesk-daemon`**，使服务器/开发机可仅安装 CLI/Daemon 实现轻量无人值守被控，桌面用户再叠加图形客户端实现主控与配置管理。
2. **Wayland 优先、X11 完整兼容**：顺应主流发行版默认 Wayland 的趋势，同时保留对 X11 传统桌面与轻量窗口管理器的完整支持。

---

## 2. 技术路线选型

### 2.1 系统架构分层

| 层级 | 推荐技术路线 | 说明与选型理由 |
| :--- | :--- | :--- |
| **共享核心** | `freedesk-core` (Rust) | 100% 复用账号 API、设备心跳、6 位配对、LAN 竞速探测、ABR 策略与音视频/剪贴板/终端协议 |
| **守护进程与 IPC** | Rust `freedesk-daemon` + `systemd` 服务 + **Unix Domain Socket** | 替代 Windows Named Pipe；支持 `systemd --user`（桌面会话）与系统级 `systemd` unit（无人值守/无头模式） |
| **组网与局域网直连** | EasyTier 2.6.4 Sidecar + UDP `48193` LAN Direct | 与 Windows 端完全一致的 LAN 发现、Happy Eyeballs 450ms 竞速与非同账号弹窗授权机制 |
| **桌面 UI 层** | **方案 A（推荐）：Tauri v2 + React**（复用 `windows/app` 前端组件、i18n 与 WebCodecs/WebGL2）<br>**方案 B（备选）：原生 GTK4 / Slint** | 优先评估 Tauri v2 + WebKitGTK 的 WebCodecs/硬件解码兼容性；若 WebKitGTK 在部分发行版硬解受限，主控播放器采用原生 GStreamer / VA-API 嵌入式表面（DMABUF）替代浏览器解码 |

### 2.2 画面采集与输入注入（双栈策略）

| 桌面环境 | 画面采集方案 | 键鼠输入注入方案 | 权限与用户体验要点 |
| :--- | :--- | :--- | :--- |
| **Wayland（现代桌面默认）** | **`xdg-desktop-portal` (`ScreenCast`) + `PipeWire`**（支持 DMA-BUF 零拷贝帧直通 GPU 编码器） | **`xdg-desktop-portal` (`RemoteDesktop`)**，兜底支持 **`libei` / `uinput`** | 首次开启共享触发系统原生 Portal 授权弹窗；支持保存 `restore_token` 实现后续重启免重复弹窗（GNOME 45+ / KDE Plasma 6+ 支持） |
| **X11（传统桌面 / 登录管理器）** | **`XShm` / `XComposite` / `XDamage`** 增量区域采集 | **`XTest` 扩展**（原生支持绝对/相对鼠标与键码映射） | 无需用户弹窗授权，适合老旧发行版、XFCE/i3 等轻量桌面及 GDM/LightDM 登录界面无人值守 |
| **无头服务器（Headless）** | **虚拟显示输出**：X11 `xserver-xorg-video-dummy` / `Xvfb`，或 Wayland `vkms` 内核虚拟 KMS + 无头合成器（如 `cage` / `weston --backend=headless`） | `XTest` 或 `uinput` 虚拟输入设备 | 无需插 HDMI 欺骗器即可按控制端需求动态创建虚拟桌面分辨率 |

### 2.3 硬件编解码与音频路线
1. **视频编解码**：
   - 统一抽象编码器接口，自动探测硬件加速优先级：
     - **Intel / AMD GPU**：**VA-API**（`libva` / GStreamer `vaapih265enc` / `vah264enc`）
     - **NVIDIA GPU**：**NVENC / NVDEC**（Video Codec SDK）
     - **兜底**：**OpenH264 / x264** 软件低延迟编码（零 B 帧、ultrafast preset）
   - 优先协商 **HEVC (`hev1`)**，不支持或解码失败自动回退 **H.264 (`avc1`)**。
2. **音频采集与静音守护（`/audio`）**：
   - 基于 **PipeWire**（现代发行版默认）或 **PulseAudio** 的 Monitor Source 采集 48 kHz 立体声系统输出，复用 `PCM16`（局域网）与 `IMA-ADPCM`（广域网）编码。
   - 远控期间通过 PipeWire/PulseAudio API 自动静音默认输出 Sink，断开时 RAII 恢复原静音状态。

### 2.4 效率工具箱适配
1. **双向共享剪贴板（`/clipboard`）**：
   - Wayland：通过 `wlr-data-control` / `ext-data-control` 协议监听剪贴板变更（GNOME 需兼容 Portal/焦点策略）。
   - X11：通过 `XFixes` (`XFixesSelectSelectionInput`) 零轮询监听 `CLIPBOARD` 变更。
   - 支持文本（≤4 MB）、PNG 图片（≤20 MB）及 `text/uri-list` 多文件/文件夹分块同步。
2. **原生远程终端（`/terminal`）**：
   - 直接基于 Linux 原生 **PTY (`openpty` / `portable-pty`)** 启动用户默认 `$SHELL`（`/bin/bash`、`/bin/zsh` 等），相比 Windows PowerShell 具备天然完整的 TTY 交互能力。
3. **本地离线 OCR**：
   - 规划集成轻量级离线 OCR 引擎（如 `tesseract` 可选依赖或 ONNX Runtime 端侧模型），保持零图片上传原则。
4. **防窥隐私黑屏（平台限制说明）**：
   - **X11**：可通过 `xrandr --output <name> --brightness 0` 或关闭物理输出（DPMS / 虚拟输出）近似实现，但部分显卡驱动下可能影响采集。
   - **Wayland**：主流合成器（Mutter/KWin）出于安全设计不提供无驱动「物理黑屏但允许录屏」API，**初期版本 Linux 被控端不强制承诺隐私黑屏**，仅在控制 Windows 主机时支持开关 Windows 隐私屏。

---

## 3. 交互形态与界面规范

### 3.1 桌面图形模式（GUI）
- 整体布局与 Windows 端保持高度一致（登录/OTP/密码管理、我的设备、局域网附近设备、6 位临时协助、沉浸式控屏窗口、4 组极简设置），并适配 Linux 桌面原生习惯：
  - **系统托盘**：遵循 **StatusNotifierItem (SNI / AppIndicator)** 规范（兼容 GNOME AppIndicator 扩展与 KDE 原生托盘），展示奔马动态状态与快捷菜单。
  - **被控提示条与局域网授权弹窗**：在 X11 下置顶悬浮；在 Wayland 下因协议限制普通应用无法自行设置全局置顶坐标，通过 **Layer Shell (`zwlr_layer_shell_v1`)**（KDE/Sway/Hyprland）或 **桌面持久化通知（`org.freedesktop.Notifications` 带「同意/拒绝」「断开」操作按钮）**（GNOME 兜底）确保操作始终可达。
  - **DPI 与分数缩放**：正确适配 GNOME/KDE 125%、150%、200% 分数缩放。

### 3.2 命令行与无头模式（CLI / Headless）
针对 Linux 开发者与运维场景，提供原生命令行管理入口 `steeddesk-cli`：
- `steeddesk-cli login --otp <email>` / `steeddesk-cli status`：纯终端完成账号登录、查看 EasyTier 虚拟 IP、物理 LAN IP 与在线心跳状态。
- `steeddesk-cli pairing create`：在无图形界面或 SSH 中快速生成 6 位临时协助配对码。
- `steeddesk-cli allow-remote on|off`：快速开关允许被控状态。
- `steeddesk-cli service install|status|logs`：一键安装与排查 `systemd` 守护服务。

---

## 4. 打包分发与权限配置

| 分发格式 | 目标发行版 | 特点与权限处理 |
| :--- | :--- | :--- |
| **`.deb`** | Ubuntu / Debian / Mint / Pop!_OS | 安装脚本（`postinst`）自动注册 `systemd` 服务、可选配置 `uinput` udev 规则与桌面入口 |
| **`.rpm`** | Fedora / RHEL / openSUSE | 同上，标准 RPM 依赖声明（PipeWire / VA-API） |
| **`AppImage`** | 全发行版通用免安装 | 单文件便携运行，适合临时协助与跨发行版快速试用 |
| **`Flatpak` / `AUR`** | SteamOS / Arch / 沙箱桌面 | 社区与生态扩展（Flatpak 需声明 Portal 权限，受限于沙箱仅适合用户态会话） |

---

## 5. 分阶段演进里程碑（Linux 端）

- **Phase L1 — 核心连通与主控 MVP**：打通 `freedesk-core` + EasyTier 组网 + Linux 图形主控端（连接 Windows/macOS 被控机、HEVC/H.264 硬件解码、键鼠透传、6 位配对码、远程终端）。
- **Phase L2 — 双向被控闭环（Wayland + X11）**：实现 `xdg-desktop-portal` + PipeWire（Wayland）与 XShm + XTest（X11）采集与输入、VA-API/NVENC 硬编、LAN Direct 局域网直连、双向剪贴板（文本/图片/文件）与 PipeWire 远程音频。
- **Phase L3 — 无头服务器与发行版打磨**：实现 `steeddesk-cli`、无头虚拟显示（`vkms`/dummy）、`restore_token` 免重复授权、登录管理器无人值守适配及 `.deb`/`.rpm`/`AppImage` 自动化发布流水线。
