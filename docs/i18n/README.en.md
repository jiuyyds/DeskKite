<div align="center">

<img src="../../app/src-tauri/icons/icon.png" width="96" height="96" alt="FreeDesk" />

<h1>FreeDesk</h1>

<p><strong>Open-source, ad-free, zero-PIN, native ultra-HD low-latency bidirectional remote desktop</strong></p>

[![Latest Release](https://img.shields.io/github/v/release/jiuyyds/FreeDesk?include_prereleases&style=flat-square&color=2563eb&label=Release)](https://github.com/jiuyyds/FreeDesk/releases/latest)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-orange?style=flat-square)](../../LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D4?style=flat-square&logo=windows)](https://github.com/jiuyyds/FreeDesk/releases/latest)
[![Engine](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Tauri%20v2-DEA584?style=flat-square&logo=rust)](../../Cargo.toml)
[![Streaming](https://img.shields.io/badge/Stream-DXGI%20%2B%20H.264%20MFT%20%2B%20WebCodecs-10B981?style=flat-square)](../../crates/freedesk-daemon/src/native_stream/mod.rs)
[![Mesh](https://img.shields.io/badge/Mesh-EasyTier%20P2P-6366F1?style=flat-square)](../../crates/freedesk-daemon/src/easytier.rs)
[![Languages](https://img.shields.io/badge/i18n-8%20Languages-EC4899?style=flat-square)](./README.en.md)
[![Downloads](https://img.shields.io/github/downloads/jiuyyds/FreeDesk/total?style=flat-square&color=16a34a&label=Downloads)](https://github.com/jiuyyds/FreeDesk/releases)

<p>
  <a href="../../README.md">简体中文</a> ·
  <a href="./README.zh-TW.md">繁體中文</a> ·
  <strong>English</strong> ·
  <a href="./README.ja.md">日本語</a> ·
  <a href="./README.ko.md">한국어</a> ·
  <a href="./README.de.md">Deutsch</a> ·
  <a href="./README.fr.md">Français</a> ·
  <a href="./README.es.md">Español</a>
</p>

<p>
  <a href="#download">Download</a> ·
  <a href="#features">Features</a> ·
  <a href="#comparison">Comparison</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#quickstart">Quick Start</a> ·
  <a href="#build">Build from Source</a> ·
  <a href="#selfhost">Self-Hosting</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

</div>

---

**FreeDesk** is an open-source, ad-free, bidirectional remote desktop client built for developers, remote work, and effortless tech support for family and friends. One single `~30.7 MB` Windows installer bundles both **Controller and Host** capabilities: a pure-Rust native H.264 streaming engine, a hardware-accelerated `WebCodecs` viewer, `EasyTier` P2P encrypted virtual networking, and a `LocalSystem` Windows service — **no external streaming apps, no port forwarding, and no 4-digit PIN codes required**, even across Windows Lock Screens and UAC elevation prompts.

> **Why FreeDesk?** Commercial free-tier remote desktop tools often throttle bandwidth, inject ads, or limit devices; self-hosting Sunshine + Moonlight requires manual VPN setup, certificate handling, and PIN pairing. FreeDesk unifies encrypted P2P networking, unattended service persistence, and zero-PIN native H.264 streaming into one clean open-source app.

---

<a id="features"></a>
## ✨ Key Features

- **⚡ Native Zero-PIN H.264 Streaming Engine**
  - Host side runs pure Rust `DXGI Desktop Duplication` (with automatic `GDI BitBlt` fallback) and `Windows Media Foundation H.264 MFT` (prioritizing NVIDIA / Intel / AMD GPU async or sync hardware encoders, low-latency CBR, 0 B-frames, with live bitrate/FPS/resolution reconfiguration).
  - Controller side uses Tauri v2's built-in `WebCodecs` hardware decoder and low-latency `SendInput` injection — **no external Moonlight/Sunshine setup or PIN code needed**.
- **🖥️ Host-Adaptive Native Resolution & Dual Viewport Modes**
  - Automatically adapts to the host's native display resolution (4K / 2K / 1080p / 720p) with instant switching between **`1:1` Native Scale** and **Fullscreen Auto-Fit**.
  - Pre-connect bandwidth & RTT probing combined with a hysteresis anti-jitter state machine smoothly schedules across 4 quality tiers:
    - **Ultra**: Native @ 60fps, 24 Mbps (P2P direct required, throughput ≥ 28 Mbps, RTT ≤ 60 ms, loss ≤ 0.5%)
    - **High**: Native @ 60fps, 12 Mbps (throughput ≥ 14 Mbps, RTT ≤ 100 ms, loss ≤ 1.5%)
    - **Balanced**: 1080p @ 30fps, 6 Mbps (throughput ≥ 7 Mbps, RTT ≤ 160 ms, loss ≤ 3.0%)
    - **Smooth**: 720p @ 30fps, 2.5 Mbps (relay / weak-network fallback)
- **🛡️ Windows System Service (Lock Screen & UAC Support)**
  - Registers `FreeDeskService` (`LocalSystem`) with a session-safe capture agent supervisor.
  - Survives reboots and lets you control the Windows Lock Screen, login prompt, and administrator UAC dialogs; includes one-click `Ctrl + Alt + Del` and quick lock shortcuts in the floating overlay toolbar.
- **🌐 EasyTier P2P Encrypted Virtual Mesh**
  - Bundles `EasyTier v2.6.4` sidecar to automatically join your devices into an isolated encrypted virtual LAN with NAT hole-punching P2P direct connections and hot-updatable public relay fallback, showing real-time peer RTT and direct/relay badges.
- **🔑 Dual Access Modes: Unattended Account & One-Time 6-Char Pairing**
  - **Same-Account Unattended**: Sign in via Email OTP or password; devices stay online automatically across reboots for one-click **Control Desktop** access.
  - **One-Time 6-Char Pairing Code (Works Without Login)**: Generate a single-use 6-character unambiguous code (`2-9`, `A-Z`, excluding `0/O/1/I/L`, 15-min TTL) for instant ad-hoc support. Disconnecting or cancelling immediately destroys both the code and ephemeral mesh credentials.
- **🔒 Privacy Transparency & Control Mutual Exclusion**
  - **Local Input Always First**: Local mouse/keyboard on the host never locks out; an always-visible mini bottom-right notice bar offers **One-Click Disconnect**, backed by an `allow_remote` master kill switch.
  - **Control Mutual Exclusion**: While your PC is being controlled remotely, outbound control actions are automatically locked to prevent nested control conflicts.
  - **Zero-Media Cloud Plane**: Cloudflare Workers + D1 handles low-frequency HTTPS auth/signaling only; local credentials are protected by Windows DPAPI and all video/input frames stay inside the encrypted mesh.
- **🌍 8-Language UI & Installer + MiSans Typography**
  - Full localization across both the app UI and NSIS installer in **简体中文, 繁體中文, English, 日本語, 한국어, Deutsch, Français, Español**.

---

<a id="comparison"></a>
## 📊 Comparison

| Feature | **FreeDesk** | Commercial Tools (Free Tier) | Manual Sunshine + Moonlight |
| :--- | :---: | :---: | :---: |
| **Open Source / No Ads or Paywalls** | ✅ GPL-3.0 | ❌ Often throttled or ad-supported | ✅ Open source, multi-component |
| **Zero-Config Experience** | ✅ Single installer, no PIN/IP | ✅ Simple | ❌ Manual VPN, certs, PIN pairing |
| **High FPS & Hardware Encoding** | ✅ DXGI + H.264 MFT + WebCodecs | ⚠️ Often capped at 30fps / SD | ✅ Up to 4K/120fps |
| **Lock Screen & UAC Support** | ✅ `FreeDeskService` (`LocalSystem`) | ✅ Supported | ⚠️ Requires manual service setup |
| **Guest 6-Char Ephemeral Pairing** | ✅ Single-use, destroyed on disconnect | ⚠️ Usually requires account | ❌ Not built-in |
| **Privacy & Control Transparency** | ✅ One-click disconnect, mutual exclusion, zero media in cloud | ⚠️ Closed-source client | ✅ Self-hosted |

---

<a id="architecture"></a>
## 🏗️ Architecture

```mermaid
flowchart TB
  subgraph Cloud["Cloud Control Plane (Cloudflare Workers + D1)"]
    API["Email OTP / Password Auth · Device Registry · 6-Char Pairing · Public Nodes (HTTPS)"]
  end

  subgraph Controller["Controller (Windows 10/11 x64)"]
    CUI["Tauri v2 UI + WebCodecs H.264 Decoder + Overlay Toolbar"]
    CD["freedesk-daemon (LocalSystem Service)"]
    CET["EasyTier Sidecar (v2.6.4)"]
    CUI <-->|"Named Pipe Local IPC"| CD
    CD <-->|"Local RPC"| CET
  end

  subgraph Host["Host (Windows 10/11 x64)"]
    HUI["Tauri v2 UI + Controlled Notice Bar"]
    HD["freedesk-daemon (LocalSystem Service)"]
    HCA["Capture Agent (DXGI / GDI + H.264 MFT + SendInput)"]
    HET["EasyTier Sidecar (v2.6.4)"]
    HUI <-->|"Named Pipe Local IPC"| HD
    HD <-->|"Session-Safe Supervisor"| HCA
    HD <-->|"Local RPC"| HET
  end

  Controller -.->|"HTTPS Control Signaling Only (Zero Media)"| API
  Host -.->|"HTTPS Control Signaling Only (Zero Media)"| API
  CET <==>|"P2P / Relay Encrypted Mesh (EasyTier)"| HET
  CUI <==>|"H.264 Video + Input Packets (ws://MeshIP:48191)"| HCA
```

---

<a id="download"></a>
## 📥 Download & Installation

### System Requirements
- **OS**: Windows 10 / Windows 11 (`x64`)
- **Runtime**: Microsoft Edge WebView2 (pre-installed on Windows 11; automatically bootstrapped on Windows 10)
- **GPU (Recommended)**: Any NVIDIA / Intel / AMD GPU with Media Foundation H.264 hardware encoder (falls back to software MFT if unavailable)

### Latest Release (`v0.1.0`)
1. Download the Windows installer from [GitHub Releases](https://github.com/jiuyyds/FreeDesk/releases/latest) (direct download: [FreeDesk_0.1.0_x64-setup.exe](https://github.com/jiuyyds/FreeDesk/releases/latest/download/FreeDesk_0.1.0_x64-setup.exe)).
2. Run the installer, choose your preferred installer language (8 languages), and click **Yes** at the UAC prompt to install the application and register `FreeDeskService`.

| Asset | Version | Size | SHA-256 |
| :--- | :---: | :---: | :--- |
| `FreeDesk_0.1.0_x64-setup.exe` | `v0.1.0` | `30.74 MB` (`32,232,719` bytes) | `1AFDA0BA144E7ACBE3E53EF109E0E79169285AE9B2A18ED8A018FF5F3687118D` |

---

<a id="quickstart"></a>
## 🚀 Quick Start

### Mode 1: Same-Account Unattended Control
1. Install and launch **FreeDesk** on both Windows PCs.
2. Sign in with the same email (via **Email OTP** or **Password**) and confirm each device's friendly name.
3. Once both devices show a green online indicator under **My Devices**, click **Control Desktop** on the target card.
4. FreeDesk probes bandwidth, selects the optimal quality tier, and opens the native desktop stream within 1–2 seconds.

### Mode 2: One-Time 6-Char Pairing Code (No Login Required)
1. Click **Guest Pairing (6-Char Code)** on the login screen (or switch to **Pairing Remote** in the sidebar when signed in).
2. **Host**: Generate a 6-character pairing code and share it with your helper.
3. **Controller**: Enter the 6-character code to establish an isolated, ephemeral encrypted mesh session.
4. **Auto-Destroy on Disconnect**: As soon as either party disconnects or cancels, the pairing code and ephemeral mesh secret are permanently destroyed on the server.

---

<a id="build"></a>
## 🛠️ Build from Source

### Project Structure

```text
FreeDesk/
├── Cargo.toml                         # Rust Workspace manifest
├── LICENSE                            # GNU GPL-3.0-or-later
├── app/                               # Tauri v2 desktop shell + React/TypeScript UI
│   ├── src/                           # 8-language UI views (Login / Dashboard / Pairing / Viewer / Settings)
│   └── src-tauri/                     # Tauri Rust host, IPC bridge, multi-language NSIS hooks
├── crates/
│   ├── freedesk-core/                 # Shared domain types, API client, adaptive quality state machine, IPC
│   └── freedesk-daemon/               # Windows LocalSystem service + EasyTier manager + native stream engine
│       └── src/native_stream/         # DXGI/GDI capture, H.264 MFT encoder, WebSocket server, SendInput
├── server/                            # Cloudflare Workers + D1 control plane & SQL migrations
├── scripts/                           # Sidecar downloader & one-click NSIS installer builder
└── docs/                              # PRD, Architecture docs & 8-language READMEs
```

### Build Instructions (PowerShell)

**Prerequisites**: Rust 1.80+, Node.js 20+, Windows 10/11 SDK with MSVC Build Tools.

```powershell
git clone https://github.com/jiuyyds/FreeDesk.git
cd FreeDesk

cd app
npm install
cd ..

# Fetches EasyTier sidecars and builds release freedesk-daemon + Tauri NSIS installer
.\scripts\build-installer.ps1
```

The compiled installer will be output to `app\src-tauri\target\release\bundle\nsis\FreeDesk_0.1.0_x64-setup.exe`.

---

<a id="selfhost"></a>
## ☁️ Self-Hosting the Control Plane

FreeDesk's control plane only handles low-frequency HTTPS signaling and never proxies video streams. Deploy your own instance to Cloudflare Workers + D1 in minutes (see [server/README.md](../../server/README.md)):

```powershell
cd server
npm install
npx wrangler login
npx wrangler d1 create freedesk-db        # Put the generated database_id into server/wrangler.toml
npx wrangler secret put JWT_SECRET       # Set a strong random secret
npm run db:migrate:remote
npm run deploy
```

---

<a id="roadmap"></a>
## 🗺️ Roadmap

- **V1 (Shipped)**
  - [x] Cloudflare Workers + D1 authentication (Email OTP & password), device registry, hot-updatable public nodes
  - [x] `freedesk-daemon` Windows `LocalSystem` service & session-safe capture supervisor
  - [x] Pure-Rust `DXGI / GDI + H.264 MFT` zero-PIN streaming & `WebCodecs` hardware decoding
  - [x] EasyTier P2P mesh, pre-connect bandwidth probe & 4-tier hysteresis adaptive bitrate
  - [x] Host-adaptive native resolution, `1:1`/fullscreen auto-fit, control mutual exclusion & 6-char ephemeral pairing
  - [x] 8-language UI & NSIS single-file installer
- **V2 (Planned)**
  - [ ] Remote audio streaming with host local mute
  - [ ] Automatic virtual display creation on headless/display-off hosts
  - [ ] macOS client (controller & host)
  - [ ] Enhanced clipboard & bidirectional drag-and-drop file transfer
  - [ ] In-app auto-updater & privacy screen blackout mode

---

## 🤝 Contributing

Issues and Pull Requests are welcome! Before opening a PR, please verify `cargo check --workspace` and `cd app && npm run build`.

---

## 🙏 Acknowledgments

- [Tauri](https://tauri.app/) · [EasyTier](https://github.com/EasyTier/EasyTier) · [Cloudflare Workers & D1](https://workers.cloudflare.com/) · [MiSans](https://hyperos.mi.com/font) · [windows-rs](https://github.com/microsoft/windows-rs)

---

## 📄 License

Licensed under the **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](../../LICENSE)**.
See also: [PRD](../../docs/PRD.md) · [Architecture Design](../../docs/ARCHITECTURE.md).
