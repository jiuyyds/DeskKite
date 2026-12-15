<div align="center">

<img src="../../../windows/app/src-tauri/icons/icon.png" width="96" height="96" alt="SteedDesk" />

<h1>SteedDesk</h1>

<p><strong>オープンソース・広告なし・PIN不要・ネイティブ超高画質・低遅延の双方向オールインワンリモートデスクトップ</strong></p>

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
  <a href="./README.zh-TW.md">繁體中文</a> ·
  <a href="./README.en.md">English</a> ·
  <strong>日本語</strong> ·
  <a href="./README.ko.md">한국어</a> ·
  <a href="./README.de.md">Deutsch</a> ·
  <a href="./README.fr.md">Français</a> ·
  <a href="./README.es.md">Español</a>
</p>

<p>
  <a href="#download">ダウンロード</a> ·
  <a href="#features">主な機能</a> ·
  <a href="#comparison">比較</a> ·
  <a href="#architecture">アーキテクチャ</a> ·
  <a href="#quickstart">クイックスタート</a> ·
  <a href="#build">ソースからビルド</a> ·
  <a href="#selfhost">セルフホスト</a> ·
  <a href="#roadmap">ロードマップ</a>
</p>

</div>

---

**SteedDesk** は、個人開発者、リモートワーク、家族や友人へのリモートサポート向けに設計されたオープンソースのリモートデスクトップクライアントです。約 `30.7 MB` の単一 Windows インストーラーで**操作側（コントローラー）と被操作側（ホスト）の双方**を統合。純粋な Rust 製ネイティブ H.264 ストリーミングエンジン、WebCodecs ハードウェアデコーダー、EasyTier P2P 暗号化仮想 LAN、および Windows システムサービス常駐を内蔵し、**外部ストリーミングソフト・ポート開放・4桁 PIN 入力なし**でロック画面や UAC 昇格ダイアログも快適に操作できます。

---

<a id="features"></a>
## ✨ 主な機能

- **⚡ PIN 不要のネイティブ H.264 ストリーミングエンジン**
  - ホスト側は純粋な Rust で実装された `DXGI Desktop Duplication`（`GDI BitBlt` 自動フォールバック付き）と `Windows Media Foundation H.264 MFT`（NVIDIA / Intel / AMD GPU 非同期・同期ハードウェアエンコーダー優先、低遅延 CBR、B フレームなし、ビットレート・FPS・解像度の動的再設定対応）を搭載。
  - コントローラー側は Tauri v2 内蔵の `WebCodecs` ハードウェアデコードと高精度 `SendInput` 入力注入を採用し、外部クライアントや PIN ペアリングを不要にしました。
- **🖥️ ホストネイティブ解像度適応 & 2つの表示モード**
  - ホスト側のネイティブ解像度（4K / 2K / 1080p / 720p）へ自動適応し、**`1:1` 原寸表示** と **フルスクリーン自動フィット** をワンクリックで切り替え可能。
  - 接続前の帯域・RTT 計測とヒステリシス制御により、4 段階の画質プロファイルを滑らかに自動切り替えします：
    - **原画 (`Ultra`)**：ネイティブ解像度 @ 60fps、24 Mbps（P2P 直結必須、実効帯域 ≥ 28 Mbps、RTT ≤ 60 ms、損失率 ≤ 0.5%）
    - **高画質 (`High`)**：ネイティブ解像度 @ 60fps、12 Mbps（実効帯域 ≥ 14 Mbps、RTT ≤ 100 ms、損失率 ≤ 1.5%）
    - **バランス (`Balanced`)**：1080p @ 30fps、6 Mbps（実効帯域 ≥ 7 Mbps、RTT ≤ 160 ms、損失率 ≤ 3.0%）
    - **スムーズ (`Smooth`)**：720p @ 30fps、2.5 Mbps（リレー・低速回線向けフォールバック）
- **🛡️ Windows システムサービス常駐（ロック画面 & UAC 対応）**
  - `FreeDeskService`（`LocalSystem` 権限）およびセッション対応キャプチャエージェント監視プロセスを自動登録。
  - 再起動直後のログイン/ロック画面や管理者 UAC 確認画面でも操作でき、上部ツールバーから `Ctrl + Alt + Del` や画面ロックをワンクリック送信できます。
- **🌐 EasyTier P2P 暗号化仮想ネットワーク**
  - `EasyTier v2.6.4` Sidecar を同梱し、同一アカウントの端末を自動で専用暗号化仮想 LAN に接続。NAT 越え P2P 直結に加え、ホットアップデート可能な公開リレーへの自動フォールバックを備えています。
- **🔑 2つの接続モード：無人常駐 & 使い捨て 6 桁ペアリングコード**
  - **同一アカウント無人アクセス**：メール OTP またはパスワードでログインし、再起動後も自動オンラインで「デスクトップを操作」から即接続。
  - **使い捨て 6 桁ペアリングコード（ログイン不要）**：紛らわしい文字（`0/O/1/I/L`）を除外した 6 桁コードを発行（有効期限 15 分、1 回限り）。切断またはキャンセル時にコードと一時仮想網の鍵がクラウドから即座に完全破棄されます。
- **🔒 プライバシー保護 & 操作排他制御**
  - ホスト側のローカルマウス・キーボードは常に優先され、画面右下のミニ通知バーから**ワンクリック切断**が可能。
  - **操作排他制御（Mutual Exclusion）**：自端末が遠隔操作されている間は、他端末への発信操作を自動ロックして多重操作を防止します。
  - Cloudflare Workers + D1 は認証・シグナリングのみ（映像トラフィック一切なし）、ローカル認証情報は Windows DPAPI で保護されます。
- **🌍 8 言語 UI & インストーラー対応（MiSans フォント採用）**
  - **简体中文、繁體中文、English、日本語、한국어、Deutsch、Français、Español** に完全対応。

---

<a id="comparison"></a>
## 📊 比較

| 機能・項目 | **SteedDesk** | 商用リモートソフト（無料版） | 手動 Sunshine + Moonlight |
| :--- | :---: | :---: | :---: |
| **オープンソース / 広告・速度制限なし** | ✅ GPL-3.0 | ❌ 帯域制限や広告表示あり | ✅ オープンソース（複数構成） |
| **ゼロ設定の導入** | ✅ 単一インストーラー、PIN/IP 不要 | ✅ 簡単 | ❌ VPN・証明書・PIN 手動設定が必要 |
| **高フレームレート & ハードウェア加速** | ✅ DXGI + H.264 MFT + WebCodecs | ⚠️ 30fps / 低画質制限が多い | ✅ 最大 4K/120fps |
| **ロック画面 / UAC 操作** | ✅ `FreeDeskService` サービス対応 | ✅ 対応 | ⚠️ サービス権限の追加設定が必要 |
| **ログイン不要の使い捨てコード** | ✅ 6 桁コード（切断時即時破棄） | ⚠️ アカウント必須が多い | ❌ 未対応 |
| **操作透明性とプライバシー** | ✅ ワンクリック切断・操作排他・映像非経由 | ⚠️ クローズドソース | ✅ セルフホスト可能 |

---

<a id="architecture"></a>
## 🏗️ システムアーキテクチャ

```mermaid
flowchart TB
  subgraph Cloud["クラウド制御プレーン (Cloudflare Workers + D1)"]
    API["メール OTP / パスワード認証 · 端末登録 · 6桁一時ペアリング · 公開ノード配信 (HTTPS)"]
  end

  subgraph Controller["操作側 (Windows 10/11 x64)"]
    CUI["Tauri v2 UI + WebCodecs H.264 デコーダー + フローティングバー"]
    CD["freedesk-daemon (LocalSystem サービス)"]
    CET["EasyTier Sidecar (v2.6.4)"]
    CUI <-->|"Named Pipe ローカル IPC"| CD
    CD <-->|"ローカル RPC"| CET
  end

  subgraph Host["被操作側 (Windows 10/11 x64)"]
    HUI["Tauri v2 UI + 被操作通知バー"]
    HD["freedesk-daemon (LocalSystem サービス)"]
    HCA["Capture Agent (DXGI / GDI + H.264 MFT + SendInput)"]
    HET["EasyTier Sidecar (v2.6.4)"]
    HUI <-->|"Named Pipe ローカル IPC"| HD
    HD <-->|"セッション安全スーパーバイザー"| HCA
    HD <-->|"ローカル RPC"| HET
  end

  Controller -.->|"制御シグナリングのみ HTTPS (映像通信なし)"| API
  Host -.->|"制御シグナリングのみ HTTPS (映像通信なし)"| API
  CET <==>|"P2P / リレー暗号化メッシュ (EasyTier)"| HET
  CUI <==>|"H.264 映像 + 入力パケット (ws://仮想IP:48191)"| HCA
```

---

<a id="download"></a>
## 📥 ダウンロードとインストール

### 動作要件
- **OS**：Windows 10 / Windows 11（64-bit `x64`）
- **ランタイム**：Microsoft Edge WebView2（Windows 11 標準搭載、Windows 10 未導入時はインストーラーが自動案内）
- **GPU（推奨）**：Media Foundation H.264 ハードウェアエンコード対応の NVIDIA / Intel / AMD GPU（非対応時はソフトウェアエンコードへ自動切替）

### 最新リリース（`v0.1.0`）
1. [GitHub Releases](https://github.com/jiuyyds/SteedDesk/releases/latest) からインストーラーをダウンロード（直接リンク：[FreeDesk_0.1.0_x64-setup.exe](https://github.com/jiuyyds/SteedDesk/releases/latest/download/FreeDesk_0.1.0_x64-setup.exe)）。
2. インストーラーを起動して言語（8 言語対応）を選択し、UAC 確認ダイアログで **「はい」** をクリックすると `FreeDeskService` まで自動インストールされます。

| ファイル名 | バージョン | サイズ | SHA-256 |
| :--- | :---: | :---: | :--- |
| `FreeDesk_0.1.0_x64-setup.exe` | `v0.1.0` | `30.74 MB` (`32,232,719` bytes) | `1AFDA0BA144E7ACBE3E53EF109E0E79169285AE9B2A18ED8A018FF5F3687118D` |

---

<a id="quickstart"></a>
## 🚀 クイックスタート

### 方法 1：同一アカウントでの常時接続
1. 2 台の Windows PC に **SteedDesk** をインストールして起動します。
2. 同じメールアドレス（**メール認証コード** または **パスワード**）でログインし、各 PC のデバイス名を確認します。
3. **「マイデバイス」** 一覧で対象 PC が緑色のオンライン状態になったら **「デスクトップを操作」** をクリックします。
4. 帯域計測後、1〜2 秒でネイティブ画質のリモートデスクトップが表示されます。

### 方法 2：ログイン不要の 6 桁ペアリングコード（一時サポート向け）
1. ログイン画面の **「ゲストペアリング（6桁コード）」**（ログイン済みの場合はサイドバーの **「ペアリング接続」**）を開きます。
2. **被操作側**：6 桁のペアリングコードを発行して相手へ伝えます。
3. **操作側**：6 桁コードを入力すると使い捨ての暗号化トンネルが確立され、即座に操作を開始できます。
4. **切断時即時破棄**：どちらかが切断・キャンセルすると、コードと一時ネットワーク鍵は即座に完全破棄されます。

---

<a id="build"></a>
## 🛠️ ソースからビルド

**前提条件**：Rust 1.80+、Node.js 20+、Windows 10/11 SDK（MSVC ビルドツール）。

```powershell
git clone https://github.com/jiuyyds/SteedDesk.git
Set-Location SteedDesk

npm --prefix windows/app ci

# EasyTier Sidecar の取得と freedesk-daemon + Tauri NSIS インストーラーの一括ビルド
.\windows\scripts\build-installer.ps1
```

成果物は `windows\app\src-tauri\target\release\bundle\nsis\*-setup.exe` に出力されます。

---

<a id="selfhost"></a>
## ☁️ コントロールプレーンのセルフホスト

制御サーバーは低頻度の HTTPS シグナリングのみを処理します。ご自身の Cloudflare アカウントへ無料でデプロイできます（詳細は [core/server/README.md](../../server/README.md)）：

```powershell
Set-Location core/server
npm install
npx wrangler login
npx wrangler d1 create freedesk-db        # 出力された database_id を core/server/wrangler.toml に設定
npx wrangler secret put JWT_SECRET       # 強力なランダムシークレットを設定
npm run db:migrate:remote
npm run deploy
```

---

<a id="roadmap"></a>
## 🗺️ ロードマップ

- **V1（実装済み）**
  - [x] Cloudflare Workers + D1 認証（メール OTP / パスワード）、端末管理、公開ノード動的配信
  - [x] `freedesk-daemon` Windows `LocalSystem` サービス & セッション安全キャプチャ監視
  - [x] 純 Rust `DXGI / GDI + H.264 MFT` PIN 不要ストリーミング & `WebCodecs` ハードウェアデコード
  - [x] EasyTier P2P 仮想網、接続前帯域計測、4 段階ヒステリシス自動画質制御
  - [x] ホストネイティブ解像度適応、`1:1` / 全画面自動フィット、操作排他制御、6 桁使い捨てペアリング
  - [x] 8 言語 UI & NSIS 単一インストーラー
- **V2（計画中）**
  - [ ] リモート音声ストリーミング & ホスト側自動ミュート
  - [ ] モニター未接続・電源オフ時の仮想ディスプレイ自動生成
  - [ ] macOS クライアント対応（操作側・被操作側）
  - [ ] 双方向ファイルドラッグ＆ドロップ転送とクリップボード拡張
  - [ ] アプリ内自動アップデート & プライバシーブラックスクリーン

---

## 🤝 コントリビューション

Issue や Pull Request を歓迎します。PR 作成前に `cargo check --workspace` および `npm --prefix windows/app run build` の成功をご確認ください。

---

## 🙏 謝辞

- [Tauri](https://tauri.app/) · [EasyTier](https://github.com/EasyTier/EasyTier) · [Cloudflare Workers & D1](https://workers.cloudflare.com/) · [MiSans](https://hyperos.mi.com/font) · [windows-rs](https://github.com/microsoft/windows-rs)

---

## 📄 ライセンス

本プロジェクトは **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](../../../LICENSE)** の下で公開されています。
関連ドキュメント：[PRD](../PRD.md) · [アーキテクチャ設計](../ARCHITECTURE.md)。
