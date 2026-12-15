<div align="center">

<img src="../../../windows/app/src-tauri/icons/icon.png" width="96" height="96" alt="SteedDesk" />

<h1>SteedDesk</h1>

<p><strong>Open-source, zero-relay P2P, native HEVC / H.264 ultra-HD low-latency bidirectional remote desktop</strong></p>

<p><em>Zero-relay P2P remote desktop in ~30 MB — Native Rust HEVC/H.264, WebGL2 CAS, no PIN, Lock-screen &amp; UAC ready.</em></p>

[![Latest Release](https://img.shields.io/github/v/release/jiuyyds/SteedDesk?include_prereleases&style=flat-square&color=2563eb&label=Release)](https://github.com/jiuyyds/SteedDesk/releases/latest)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-orange?style=flat-square)](../../../LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D4?style=flat-square&logo=windows)](https://github.com/jiuyyds/SteedDesk/releases/latest)
[![Engine](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Tauri%20v2-DEA584?style=flat-square&logo=rust)](../../../Cargo.toml)
[![Streaming](https://img.shields.io/badge/Stream-DXGI%20%2B%20HEVC%2FH.264%20MFT%20%2B%20WebGL2%20CAS-10B981?style=flat-square)](../../../windows/daemon/src/native_stream/mod.rs)
[![Mesh](https://img.shields.io/badge/Mesh-EasyTier%20P2P-6366F1?style=flat-square)](../../../windows/daemon/src/easytier.rs)
[![Languages](https://img.shields.io/badge/i18n-8%20Languages-EC4899?style=flat-square)](./README.en.md)

<p>
  <a href="../../../README.md">简体中文</a> ·
  <a href="./README.zh-TW.md">繁體中文</a> ·
  <strong>English</strong> ·
  <a href="./README.ja.md">日本語</a> ·
  <a href="./README.ko.md">한국어</a> ·
  <a href="./README.de.md">Deutsch</a> ·
  <a href="./README.fr.md">Français</a> ·
  <a href="./README.es.md">Español</a>
</p>

<p>
  <a href="#advantages">Key Advantages</a> ·
  <a href="#compatibility">Devices &amp; Resolutions</a> ·
  <a href="#comparison">Comparison</a> ·
  <a href="#roadmap">Architecture &amp; Roadmap</a> ·
  <a href="#download">Download</a> ·
  <a href="#quickstart">Quick Start</a> ·
  <a href="#build">Build from Source</a> ·
  <a href="#selfhost">Self-Hosting</a>
</p>

</div>

---

**SteedDesk** is an open-source, ad-free, bidirectional P2P remote desktop client built for developers, remote work, and effortless tech support. A single `~30.7 MB` installer bundles both **Controller and Host** capabilities:

- **Zero Video Relay When Connected via P2P**: Built-in `EasyTier` decentralized virtual mesh performs automatic NAT hole-punching so desktop video frames and keyboard/mouse packets travel directly peer-to-peer. The cloud control plane only handles low-frequency auth & signaling (**zero media traffic touches the cloud**).
- **Native GPU Codec Pipeline + Zero-Config Launch**: Pure Rust `DXGI Desktop Duplication` + `Media Foundation (HEVC / H.264 MFT)` hardware encoding paired with `WebCodecs` decoding and `WebGL2 CAS` sharpening — **no external Sunshine/Moonlight, no port forwarding, and no 4-digit PIN codes**, working seamlessly across Windows Lock Screens and UAC prompts.

---

<a id="advantages"></a>
## ✨ Standout Advantages

1. **🚀 True Zero-Relay P2P Direct Streaming**
   - Devices under the same account or temporary pairing sessions form an encrypted end-to-end virtual mesh via `EasyTier`, prioritizing direct NAT hole-punching without commercial bandwidth caps or throttling (seamlessly falling back to public relays only on strict symmetric NATs).
   - The Cloudflare Workers + D1 control plane handles authentication, device discovery, and ephemeral pairing signals only — **zero video or input data passes through the server**.

2. **⚡ Dual-Codec GPU Acceleration (HEVC / H.264) + WebGL2 CAS Sharpening**
   - Negotiates **HEVC (`hev1`)** first with automatic fallback to **H.264 (`avc1`)**, utilizing NVIDIA NVENC / Intel QSV / AMD VCN async & sync Media Foundation encoders (low-latency CBR, 0 B-frames, live bitrate/FPS/resolution switching).
   - Renders decoded frames with a custom **WebGL2 Contrast Adaptive Sharpening (CAS)** shader (`Auto / Strong / Off`) so text remains razor-sharp on high-DPI displays and during downscaling/upscaling.

3. **📦 All-in-One ~30.7 MB Client — No External Streamers or PIN Codes**
   - Unlike DIY Sunshine + Moonlight + virtual VPN stacks, SteedDesk packages the daemon, capture agent, mesh engine, and hardware player into one lightweight installer.

4. **🛡️ System Service Persistence (Lock Screen & UAC Support)**
   - Registers a `LocalSystem` Windows service with a session-safe capture agent supervisor, surviving reboots and supporting Windows login screens and administrator UAC elevation dialogs.

5. **🔑 Dual Access Modes & Ephemeral Security**
   - **Same-Account Unattended**: Email OTP or password login, auto-online on boot, one-click **Control Desktop**, and live P2P/Relay route & RTT badges.
   - **Login-Free 6-Char Pairing Code**: Generate an unambiguous 6-character code (`2-9`, `A-Z`, excluding `0/O/1/I/L`) for instant ad-hoc support. Disconnecting or cancelling immediately destroys both the code and ephemeral mesh keys.
   - **Local-First & Mutual Exclusion**: Local mouse/keyboard never lock out; an always-visible notice bar provides **One-Click Disconnect**, and outbound control is locked while being controlled.

---

<a id="compatibility"></a>
## 🖥️ Supported Devices & Resolution Matrix

### 1. Devices, OS & Hardware Acceleration

| Category | Status | Details |
| :--- | :---: | :--- |
| **Operating System** | ✅ Windows 10 (1903+) / Windows 11 (`x64`) | Native support (WebView2 built into Win11; auto-guided on Win10 if absent) |
| **Hardware Encoding** | ✅ NVIDIA / Intel / AMD GPUs | Auto-enumerates Media Foundation hardware MFTs (HEVC preferred, H.264 fallback, software fallback if unavailable) |
| **Hardware Decoding** | ✅ WebCodecs + WebGL2 | Probes hardware HEVC/H.264 `VideoDecoder` support and renders via WebGL2 CAS |
| **Cross-Platform** | 🗓️ macOS / Linux / Android / iOS | Planned in Technical Roadmap Phase 3 |

### 2. Resolutions, Refresh Rates & High-DPI Compatibility

- **Host Capture & Live Resolution Switching**:
  - Natively adapts to **4K (3840×2160)**, **2K/QHD (2560×1440)**, **1080p (1920×1080)**, **720p (1280×720)**, **16:10 (`2560×1600` / `1920×1200`)**, and **21:9 Ultrawide (`3440×1440`)** displays.
  - Switch live in the viewer topbar between **Native / 2K / 1080p / 720p**, with optional Virtual Display preference for headless hosts.
- **Controller Viewport & Multi-DPI Scaling**:
  - **Dynamic DPI Awareness**: Supports **100%–200%** Windows display scaling and watches `devicePixelRatio` changes when dragging the viewer across monitors with mixed DPI, re-syncing physical canvas pixels and CAS sharpness automatically.
  - **Dual Viewport Modes**: Automatically sizes to **`1:1` physical pixel** window if it fits the local work area, or enters **Fullscreen Auto-Fit** with a top hover pill toolbar.
  - **Responsive App UI**: Tested across **720p / 1366×768 laptops, split-screen windows (≥ 620px wide), 1080p, 2K, and 4K** displays with collapsible topbar controls and zero horizontal overflow.

### 3. 4-Tier Adaptive Bitrate (ABR) State Machine

Pre-connect bandwidth & RTT probing plus hysteresis scheduling (3 bad samples to downgrade, 5 good samples + 30s cooldown to step up):

| Tier | Target Resolution & FPS | Target Bitrate | Requirements |
| :--- | :--- | :---: | :--- |
| **Ultra** | Native @ **60fps** | `16 Mbps` | **P2P Direct Required** · Throughput ≥ 20 Mbps · RTT ≤ 60 ms · Loss ≤ 0.5% |
| **High** | Native @ **60fps** | `6 Mbps` | Throughput ≥ 8 Mbps · RTT ≤ 100 ms · Loss ≤ 1.5% |
| **Balanced** | **1080p** @ **60fps** | `3 Mbps` | Throughput ≥ 3.5 Mbps · RTT ≤ 160 ms · Loss ≤ 2.5% |
| **Smooth** | **720p** @ **30fps** | `1.2 Mbps` | Relay / weak-network fallback |

---

<a id="comparison"></a>
## 📊 Comparison

| Dimension | **SteedDesk** | Commercial Free Tiers | DIY Sunshine + Moonlight |
| :--- | :---: | :---: | :---: |
| **Open-Source & Ad-Free** | ✅ GPL-3.0 | ❌ Ads, speed & FPS caps | ✅ Open-source, multi-component |
| **Zero-Relay P2P Mesh** | ✅ Built-in EasyTier NAT traversal | ⚠️ Often forced through throttled relays | ⚠️ Requires manual VPN / port forwarding |
| **Zero-Config Setup** | ✅ ~30.7 MB all-in-one, no PIN | ✅ Simple | ❌ Manual virtual driver, certs & PIN |
| **High FPS & HW Codec** | ✅ DXGI + HEVC/H.264 MFT + WebCodecs + CAS | ⚠️ Often capped at 30fps / SD | ✅ Up to 4K/120fps |
| **Lock Screen / UAC** | ✅ `LocalSystem` service | ✅ Supported | ⚠️ Extra service setup |
| **Login-Free Ad-Hoc Code** | ✅ 6-char code, destroyed on exit | ⚠️ Usually requires account/policies | ❌ Not supported |
| **Privacy & Control** | ✅ One-click disconnect, zero cloud media | ⚠️ Closed-source traffic rules | ✅ Self-hostable |

---

<a id="roadmap"></a>
## 🏗️ System Architecture & Technical Roadmap

### Architecture Overview

```mermaid
flowchart TB
  subgraph Cloud["Cloud Control Plane (Cloudflare Workers + D1)"]
    API["Email OTP / Password Auth · Device Registry · 6-Char Ephemeral Pairing · Public Nodes (HTTPS, Zero Media)"]
  end

  subgraph Controller["Controller (Windows 10/11 x64)"]
    CUI["Tauri v2 UI + WebCodecs HW Decode + WebGL2 CAS Shader"]
    CD["freedesk-daemon (LocalSystem Service)"]
    CET["EasyTier Sidecar (v2.6.4)"]
    CUI <-->|"Named Pipe Local IPC"| CD
    CD <-->|"Local RPC"| CET
  end

  subgraph Host["Host (Windows 10/11 x64)"]
    HUI["Tauri v2 UI + One-Click Disconnect Notice Bar"]
    HD["freedesk-daemon (LocalSystem Service)"]
    HCA["Capture Agent (DXGI / GDI + HEVC/H.264 MFT + SendInput)"]
    HET["EasyTier Sidecar (v2.6.4)"]
    HUI <-->|"Named Pipe Local IPC"| HD
    HD <-->|"Session-Safe Agent Supervisor"| HCA
    HD <-->|"Local RPC"| HET
  end

  Controller -.->|"Low-Frequency Control Signaling (HTTPS)"| API
  Host -.->|"Low-Frequency Control Signaling (HTTPS)"| API
  CET <==>|"EasyTier P2P Encrypted Tunnel (Auto Relay Fallback)"| HET
  CUI <==>|"HEVC/H.264 Stream + Binary Input (ws://VirtualIP:48191)"| HCA
```

### Technical Roadmap

- **Phase 1: Zero-Relay P2P Core Loop (✅ Complete)**
  - Cloudflare Workers + D1 serverless control plane (OTP/password auth, device registry, 6-char pairing, hot-updatable public nodes)
  - Windows `LocalSystem` service + session-safe capture agent (Lock Screen & UAC support)
  - Pure Rust `DXGI / GDI` capture + `HEVC / H.264 MFT` encoding + `WebCodecs` decoding + `WebGL2 CAS` sharpening
  - `EasyTier` P2P virtual LAN, pre-connect probe & 4-tier hysteresis ABR controller
  - 8-language responsive UI, mixed-DPI window scaling & single-file NSIS installer

- **Phase 2: Daily Usability Enhancements (🚧 In Progress)**
  - Remote audio capture (WASAPI Loopback) with optional local host mute
  - Automatic Virtual Display creation/management for headless hosts
  - Bidirectional clipboard sync & direct P2P drag-and-drop file transfer
  - In-app auto-updater & privacy screen curtain mode

- **Phase 3: Cross-Platform Expansion (🗓️ Planned)**
  - macOS client (ScreenCaptureKit + VideoToolbox, host & controller)
  - Linux client (Wayland PipeWire / X11 + VA-API / NVENC)
  - Mobile controller clients (Android / iOS touch & modifier shortcuts)

- **Phase 4: Advanced Transport & Pro Features (🔮 Future)**
  - Multi-monitor switching & isolated virtual display output
  - AV1 hardware encoding & QUIC / UDP low-latency congestion control
  - Hardware cursor overlay separation & gamepad passthrough (ViGEmBus)

---

<a id="download"></a>
## 📥 Download & Installation

- **OS**: Windows 10 (1903+) / Windows 11 (`x64`)
- **Runtime**: Microsoft Edge WebView2 (pre-installed on Windows 11; guided setup on Windows 10 if missing)
- **Download**: Grab the latest NSIS installer from [GitHub Releases](https://github.com/jiuyyds/SteedDesk/releases/latest) and accept the UAC prompt to register the background service.

---

<a id="quickstart"></a>
## 🚀 Quick Start

- **Same-Account Unattended**: Install **SteedDesk** on both PCs, sign in with the same email (OTP or password), wait for the green P2P status dot, and click **Control Desktop**.
- **Login-Free 6-Char Pairing**: Click **Guest Pairing**, generate a 6-character code on the host, enter it on the controller, and click **Launch Stream**. Disconnecting destroys the code and ephemeral mesh keys immediately.

---

<a id="build"></a>
## 🛠️ Build from Source

**Prerequisites**: Rust (1.80+), Node.js (20+), Windows 10/11 SDK & MSVC Build Tools.

```powershell
git clone https://github.com/jiuyyds/SteedDesk.git
Set-Location SteedDesk

npm --prefix windows/app ci

.\windows\scripts\build-installer.ps1
```

The NSIS installer will be output under `windows\app\src-tauri\target\release\bundle\nsis\`.

---

<a id="selfhost"></a>
## ☁️ Self-Hosting the Control Plane

```powershell
Set-Location core/server
npm install
npx wrangler login
npx wrangler d1 create freedesk-db        # put database_id into core/server/wrangler.toml
npx wrangler secret put JWT_SECRET
npm run db:migrate:remote
npm run deploy
```

See [core/server/README.md](../../server/README.md) for details.

---

## 📄 License

Licensed under **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](../../../LICENSE)**.
See [PRD](../PRD.md) and [Architecture](../ARCHITECTURE.md) for full specs.
