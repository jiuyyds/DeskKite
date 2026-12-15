<div align="center">

<img src="../../../windows/app/src-tauri/icons/icon.png" width="96" height="96" alt="SteedDesk" />

<h1>SteedDesk</h1>

<p><strong>開源 · 無廣告 · 免 PIN 碼 · 原生超高畫質低延遲的雙向一體遠端桌面用戶端</strong></p>

[![Latest Release](https://img.shields.io/github/v/release/jiuyyds/SteedDesk?include_prereleases&style=flat-square&color=2563eb&label=Release)](https://github.com/jiuyyds/SteedDesk/releases/latest)
[![License](https://img.shields.io/badge/License-GPL--3.0--or--later-orange?style=flat-square)](../../../LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D4?style=flat-square&logo=windows)](https://github.com/jiuyyds/SteedDesk/releases/latest)
[![Engine](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Tauri%20v2-DEA584?style=flat-square&logo=rust)](../../../Cargo.toml)
[![Streaming](https://img.shields.io/badge/Stream-DXGI%20%2B%20H.264%20MFT%20%2B%20WebCodecs-10B981?style=flat-square)](../../../windows/daemon/src/native_stream/mod.rs)
[![Mesh](https://img.shields.io/badge/Mesh-EasyTier%20P2P-6366F1?style=flat-square)](../../../windows/daemon/src/easytier.rs)
[![Languages](https://img.shields.io/badge/i18n-8%20Languages-EC4899?style=flat-square)](./README.en.md)
[![Downloads](https://img.shields.io/github/downloads/jiuyyds/SteedDesk/total?style=flat-square&color=16a34a&label=Downloads)](https://github.com/jiuyyds/SteedDesk/releases)

<p>
  <a href="../../../README.md">简体中文</a> ·
  <strong>繁體中文</strong> ·
  <a href="./README.en.md">English</a> ·
  <a href="./README.ja.md">日本語</a> ·
  <a href="./README.ko.md">한국어</a> ·
  <a href="./README.de.md">Deutsch</a> ·
  <a href="./README.fr.md">Français</a> ·
  <a href="./README.es.md">Español</a>
</p>

<p>
  <a href="#download">立即下載</a> ·
  <a href="#features">核心特色</a> ·
  <a href="#comparison">方案比較</a> ·
  <a href="#architecture">系統架構</a> ·
  <a href="#quickstart">快速上手</a> ·
  <a href="#build">從原始碼建置</a> ·
  <a href="#selfhost">私有部署</a> ·
  <a href="#roadmap">開發藍圖</a>
</p>

</div>

---

**SteedDesk** 是一款專為個人開發者、遠距辦公與親友技術協助打造的開源遠端桌面工具。僅需單一約 `30.7 MB` 的 Windows 安裝程式，即可同時具備**主控與被控雙向一體**能力：內建純 Rust 原生 H.264 串流引擎與 WebCodecs 硬體解碼播放器、EasyTier P2P 加密虛擬組網與 Windows 系統服務常駐，無需安裝第三方串流軟體、無需通訊埠轉發、無需輸入 4 位 PIN 碼，即可在鎖定畫面、UAC 權限確認視窗與跨網段環境下流暢遠控。

> **為什麼開發 SteedDesk？** 傳統商業遠端工具常伴隨會員限速、廣告彈窗或裝置數量限制；而自行架設 Sunshine + Moonlight 則需處理組網、憑證與 4 位 PIN 配對。SteedDesk 將加密虛擬網路、系統服務保活與原生 H.264 零感知串流整合進一個簡潔的開源桌面應用中。

---

<a id="features"></a>
## ✨ 核心特色

- **⚡ 原生免 PIN 碼 H.264 串流引擎**
  - 被控端採用純 Rust 實作 `DXGI Desktop Duplication`（自動回退 `GDI BitBlt`）與 `Windows Media Foundation H.264 MFT`（優先呼叫 NVIDIA / Intel / AMD GPU 非同步或同步硬體編碼器，低延遲 CBR、零 B 幀，支援即時動態調整碼率、幀率與解析度）。
  - 主控端內建 Tauri v2 `WebCodecs` 硬體解碼與高精度 `SendInput` 鍵鼠注入，**無需安裝任何第三方串流器或手動輸入 PIN 碼**。
- **🖥️ 主機原生解析度自適應與雙檢視模式**
  - 自動匹配被控端原生桌面解析度（支援 4K / 2K / 1080p / 720p），支援 **`1:1` 原始尺寸** 與 **全螢幕自適應縮放** 一鍵切換。
  - 連線前自動執行頻寬與 RTT 探測，配合滯後防抖狀態機在 4 種畫質檔位間平順切換：
    - **原畫 (`Ultra`)**：原生解析度 @ 60fps，24 Mbps（需 P2P 直連，實測頻寬 ≥ 28 Mbps，RTT ≤ 60 ms，封包遺失 ≤ 0.5%）
    - **高畫質 (`High`)**：原生解析度 @ 60fps，12 Mbps（實測頻寬 ≥ 14 Mbps，RTT ≤ 100 ms，封包遺失 ≤ 1.5%）
    - **均衡 (`Balanced`)**：1080p @ 30fps，6 Mbps（實測頻寬 ≥ 7 Mbps，RTT ≤ 160 ms，封包遺失 ≤ 3.0%）
    - **流暢保底 (`Smooth`)**：720p @ 30fps，2.5 Mbps（中繼或弱網環境保底）
- **🛡️ Windows 系統服務常駐（支援鎖定畫面與 UAC 控制）**
  - 安裝程式自動註冊 `FreeDeskService`（`LocalSystem` 權限）與互動式工作階段擷取守護行程（Session-safe Capture Agent）。
  - 電腦重開機停留在 Windows 登入/鎖定畫面，或彈出管理員 UAC 確認視窗時皆可正常操作；懸浮工具列支援一鍵傳送 `Ctrl + Alt + Del` 與快速鎖定螢幕。
- **🌐 EasyTier P2P 加密虛擬區域網路**
  - 內建 `EasyTier v2.6.4` Sidecar，同帳號裝置自動加入專屬加密虛擬內網，優先嘗試 NAT 穿透 P2P 直連，失敗時自動備援可熱更新的公共中繼節點；即時顯示在線狀態、延遲與直連/中繼路由狀態。
- **🔑 雙模式連線：同帳號無人值守 & 一次性 6 位配對碼**
  - **同帳號無人值守**：支援信箱驗證碼（OTP）或密碼登入，開機自動上線，在裝置清單中一鍵「控制桌面」。
  - **一次性 6 位配對碼（免登入可用）**：未登入或已登入皆可產生 6 位無歧義配對碼（排除 `0/O/1/I/L`），單次有效（15 分鐘過期），任一方中斷連線或取消等待後立即永久銷毀配對碼與臨時虛擬網憑證。
- **🔒 隱私透明與控制互斥保護**
  - **本地始終優先**：被控端本地滑鼠鍵盤隨時可接手操作，螢幕角落常駐迷你提醒條並提供**一鍵立即中斷**；主畫面提供「允許本機被控制」總開關。
  - **控制互斥鎖**：本機正在被遠端控制時，自動鎖定對外發起控制，避免巢狀控制與操作衝突。
  - **零畫面過雲**：Cloudflare Workers + D1 僅處理低頻驗證與配對信令，本地憑證使用 Windows DPAPI 加密儲存，所有桌面視訊流與輸入指令均於端對端虛擬內網中傳輸。
- **🌍 8 國語言與 MiSans 字體**
  - 應用程式介面與 NSIS 安裝程式均完整支援 **简体中文、繁體中文、English、日本語、한국어、Deutsch、Français、Español**，並內嵌小米 MiSans 字體。

---

<a id="comparison"></a>
## 📊 方案比較

| 比較項目 | **SteedDesk** | 商業遠端軟體（免費版） | 手動架設 Sunshine + Moonlight |
| :--- | :---: | :---: | :---: |
| **開源無廣告 / 無會員限速** | ✅ GPL-3.0 完全開源 | ❌ 常有限速、畫質限制或廣告 | ✅ 開源但需多元件分別維護 |
| **零設定開箱即用** | ✅ 單一安裝包，免輸 PIN 與 IP | ✅ 上手簡單 | ❌ 需自行設定虛擬網卡、憑證與配對 |
| **高幀率與硬體加速** | ✅ DXGI + H.264 MFT + WebCodecs | ⚠️ 免費版常限 30fps / 低解析度 | ✅ 最高 4K/120fps |
| **鎖定畫面 / UAC 控制** | ✅ `FreeDeskService` 系統服務支援 | ✅ 支援 | ⚠️ 需額外調整系統服務權限 |
| **免登入一次性臨時遠控** | ✅ 6 位配對碼，斷線即永久銷毀 | ⚠️ 通常仍須登入或受限於策略 | ❌ 不支援一次性虛擬通道 |
| **控制透明與隱私邊界** | ✅ 一鍵中斷提醒條、控制互斥、零視訊過雲 | ⚠️ 閉源用戶端 | ✅ 私有可控 |

---

<a id="architecture"></a>
## 🏗️ 系統架構

```mermaid
flowchart TB
  subgraph Cloud["雲端控制面 (Cloudflare Workers + D1)"]
    API["信箱 OTP / 密碼驗證 · 裝置註冊 · 6 位臨時配對 · 公共節點下發 (HTTPS)"]
  end

  subgraph Controller["主控端 (Windows 10/11 x64)"]
    CUI["Tauri v2 介面 + WebCodecs H.264 硬解 + 懸浮工具列"]
    CD["freedesk-daemon (LocalSystem 系統服務)"]
    CET["EasyTier Sidecar (v2.6.4)"]
    CUI <-->|"Named Pipe 本地 IPC"| CD
    CD <-->|"本地 RPC"| CET
  end

  subgraph Host["被控端 (Windows 10/11 x64)"]
    HUI["Tauri v2 介面 + 右下角被控提醒條"]
    HD["freedesk-daemon (LocalSystem 系統服務)"]
    HCA["Capture Agent (DXGI / GDI + H.264 MFT + SendInput)"]
    HET["EasyTier Sidecar (v2.6.4)"]
    HUI <-->|"Named Pipe 本地 IPC"| HD
    HD <-->|"工作階段安全行程守護"| HCA
    HD <-->|"本地 RPC"| HET
  end

  Controller -.->|"低頻控制信令 HTTPS (零影像流量)"| API
  Host -.->|"低頻控制信令 HTTPS (零影像流量)"| API
  CET <==>|"P2P 打洞 / 中繼加密虛擬內網 (EasyTier)"| HET
  CUI <==>|"H.264 視訊流 + 鍵鼠封包 (ws://虛擬IP:48191)"| HCA
```

---

<a id="download"></a>
## 📥 下載與安裝

### 系統需求
- **作業系統**：Windows 10 / Windows 11（64 位元 `x64`）
- **執行環境**：Windows 內建 Edge WebView2（Windows 11 預設內建；Windows 10 若缺少，安裝程式會自動協助安裝）
- **硬體編碼（建議）**：支援 H.264 Media Foundation 硬體編碼之 NVIDIA / Intel / AMD 顯示卡（無硬編時自動切換為軟體編碼）

### 最新發行版（`v0.1.0`）
1. 前往 [GitHub Releases](https://github.com/jiuyyds/SteedDesk/releases/latest) 下載安裝程式（或直接下載：[FreeDesk_0.1.0_x64-setup.exe](https://github.com/jiuyyds/SteedDesk/releases/latest/download/FreeDesk_0.1.0_x64-setup.exe)）。
2. 執行安裝程式並選擇介面語言（支援 8 種語言），於 UAC 提示視窗點擊 **「是」**，系統將自動安裝應用程式並註冊啟動 `FreeDeskService`。

| 檔案名稱 | 版本 | 大小 | SHA-256 雜湊值 |
| :--- | :---: | :---: | :--- |
| `FreeDesk_0.1.0_x64-setup.exe` | `v0.1.0` | `30.74 MB` (`32,232,719` bytes) | `1AFDA0BA144E7ACBE3E53EF109E0E79169285AE9B2A18ED8A018FF5F3687118D` |

---

<a id="quickstart"></a>
## 🚀 快速上手

### 模式一：同帳號裝置免密直連（適合個人多台電腦或家人常用設備）
1. 在兩台 Windows 電腦上安裝並開啟 **SteedDesk**。
2. 使用同一個信箱登入（支援 **信箱驗證碼一鍵註冊/登入** 或 **密碼登入**），並確認本機裝置名稱。
3. 等待虛擬內網自動連線後，即可在 **「我的設備」** 看到上線裝置與綠色狀態燈。
4. 點擊目標裝置的 **「控制桌面」**，客戶端會先執行頻寬探測並於 1~2 秒內進入遠端桌面；頂部懸浮工具列可隨時切換 **原畫 / 高畫質 / 均衡 / 流暢**、`1:1` 與全螢幕模式、傳送 `Ctrl + Alt + Del` 或快速鎖定。

### 模式二：免登入 6 位配對碼臨時協助（適合一次性協助朋友）
1. 於登入畫面點擊 **「無登入臨時遠控（6 位單次配對碼）」**（登入後亦可於左側導覽列切換至 **「配對碼遠控」**）。
2. **被控端**：申請並取得 **6 位配對碼** 傳給協助者。
3. **主控端**：輸入該 6 位配對碼即可建立單次加密通道開始控屏。
4. **中斷即銷毀**：任一方斷線或取消等待，雲端即刻永久清除配對碼與臨時網路金鑰，無法使用舊碼重新連線。

---

<a id="build"></a>
## 🛠️ 從原始碼建置

### 專案目錄結構

```text
SteedDesk/
├── Cargo.toml                         # Rust Workspace 設定
├── LICENSE                            # GNU GPL-3.0-or-later 授權條款
├── core/
│   ├── src/                           # freedesk-core 共用資料結構、API 用戶端、自適應畫質與串流協定
│   ├── server/                        # Cloudflare Workers + D1 控制面後端與資料庫遷移腳本
│   ├── docs/                          # 產品需求文件、技術架構設計與多語系 README
│   └── poc/                           # 技術驗證腳本
├── windows/
│   ├── app/                           # Tauri v2 桌面端
│   │   ├── src/                       # React/TypeScript 介面與串流檢視器
│   │   └── src-tauri/                 # 獨立 Rust 工作區、Named Pipe 橋接、NSIS 安裝腳本
│   ├── daemon/                        # Windows 系統服務守護行程、EasyTier 管理與原生串流引擎
│   │   └── src/native_stream/         # DXGI/GDI 擷取、HEVC/H.264 MFT 編碼、WebSocket 推送、SendInput
│   ├── ipc/                           # Windows 應用程式與系統服務的本機通訊協定
│   ├── scripts/                       # 執行環境下載、安裝包建置、發佈與顯示器偵測腳本
│   └── runtime/                       # 腳本下載的 EasyTier 執行環境
├── mac/                               # macOS
├── ios/                               # iPhone 與 iPad
├── android/
└── linux/
```

### 建置步驟（PowerShell）

**事前準備**：Rust 1.80+、Node.js 20+、Windows 10/11 SDK 與 MSVC 建置工具。

```powershell
git clone https://github.com/jiuyyds/SteedDesk.git
Set-Location SteedDesk

npm --prefix windows/app ci

# 自動下載 EasyTier Sidecar 並編譯 freedesk-daemon + Tauri NSIS 安裝包
.\windows\scripts\build-installer.ps1
```

建置輸出路徑：`windows\app\src-tauri\target\release\bundle\nsis\*-setup.exe`。

---

<a id="selfhost"></a>
## ☁️ 私有部署雲端控制面

SteedDesk 控制面僅傳遞低頻 HTTPS 信令，完全不經手畫面流量。可參考 [core/server/README.md](../../server/README.md) 部署至個人 Cloudflare 帳號：

```powershell
Set-Location core/server
npm install
npx wrangler login
npx wrangler d1 create freedesk-db        # 將產出的 database_id 寫入 core/server/wrangler.toml
npx wrangler secret put JWT_SECRET       # 設定高強度 JWT 金鑰
npm run db:migrate:remote
npm run deploy
```

---

<a id="roadmap"></a>
## 🗺️ 開發藍圖

- **V1（已完成核心功能閉環）**
  - [x] Cloudflare Workers + D1 信箱 OTP / 密碼驗證、裝置管理與公共節點熱更新
  - [x] `freedesk-daemon` Windows `LocalSystem` 服務與工作階段安全擷取守護
  - [x] 原生 `DXGI / GDI + H.264 MFT` 免 PIN 串流與 `WebCodecs` 硬體解碼
  - [x] EasyTier P2P 加密組網、連前頻寬探測與 4 檔畫質滯後自適應切換
  - [x] 主機原生解析度適配、`1:1` / 全螢幕縮放、控制互斥與一次性 6 位配對碼
  - [x] 8 國語言 UI 與 Windows NSIS 安裝程式
- **V2（規劃中）**
  - [ ] 遠端音訊串流與被控端本地靜音
  - [ ] 無實體顯示器時自動建立虛擬顯示器
  - [ ] macOS 雙向用戶端支援
  - [ ] 剪貼簿強化與雙向檔案拖曳傳輸
  - [ ] 應用內自動更新與隱私黑屏模式

---

## 🤝 參與貢獻

歡迎提交 Issue 或 Pull Request！提交前請先執行 `cargo check --workspace` 與 `npm --prefix windows/app run build` 確認建置無誤。

---

## 🙏 致謝

- [Tauri](https://tauri.app/) · [EasyTier](https://github.com/EasyTier/EasyTier) · [Cloudflare Workers & D1](https://workers.cloudflare.com/) · [MiSans](https://hyperos.mi.com/font) · [windows-rs](https://github.com/microsoft/windows-rs)

---

## 📄 授權條款

本專案採用 **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](../../../LICENSE)** 授權條款釋出。
更多文件：[產品需求文件 (PRD)](../PRD.md) · [技術架構設計](../ARCHITECTURE.md)。
