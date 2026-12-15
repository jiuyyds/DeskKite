<div align="center">

<img src="../../../windows/app/src-tauri/icons/icon.png" width="96" height="96" alt="SteedDesk" />

<h1>SteedDesk</h1>

<p><strong>오픈소스 · 광고 없음 · PIN 입력 불필요 · 네이티브 초고화질 저지연 양방향 원격 데스크톱</strong></p>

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
  <a href="./README.ja.md">日本語</a> ·
  <strong>한국어</strong> ·
  <a href="./README.de.md">Deutsch</a> ·
  <a href="./README.fr.md">Français</a> ·
  <a href="./README.es.md">Español</a>
</p>

<p>
  <a href="#download">다운로드</a> ·
  <a href="#features">주요 기능</a> ·
  <a href="#comparison">비교</a> ·
  <a href="#architecture">아키텍처</a> ·
  <a href="#quickstart">빠른 시작</a> ·
  <a href="#build">소스 빌드</a> ·
  <a href="#selfhost">셀프 호스팅</a> ·
  <a href="#roadmap">로드맵</a>
</p>

</div>

---

**SteedDesk**는 개발자, 원격 근무 및 가족·지인 원격 지원을 위해 설계된 오픈소스 원격 데스크톱 클라이언트입니다. 약 `30.7 MB`의 단일 Windows 설치 파일 하나에 **제어측(Controller)과 피제어측(Host) 양방향 기능**이 모두 포함되어 있습니다. 순수 Rust 기반 네이티브 H.264 스트리밍 엔진, WebCodecs 하드웨어 디코더, EasyTier P2P 암호화 가상 네트워크, Windows 시스템 서비스 상주 기능을 내장하여 **외부 스트리밍 앱 설치, 포트 포워딩, 4자리 PIN 입력 없이** 잠금 화면과 UAC 권한 상승 창까지 매끄럽게 원격 제어할 수 있습니다.

---

<a id="features"></a>
## ✨ 주요 기능

- **⚡ PIN 없는 네이티브 H.264 스트리밍 엔진**
  - 호스트 측은 순수 Rust로 구현된 `DXGI Desktop Duplication`(`GDI BitBlt` 자동 폴백 포함)과 `Windows Media Foundation H.264 MFT`(NVIDIA / Intel / AMD GPU 비동기·동기 하드웨어 인코더 우선, 저지연 CBR, B-프레임 0, 실시간 비트레이트·FPS·해상도 재설정 지원)를 사용합니다.
  - 제어 측은 Tauri v2 내장 `WebCodecs` 하드웨어 디코더와 정밀한 `SendInput` 입력 주입을 사용하므로 별도의 스트리밍 도구나 PIN 입력이 필요 없습니다.
- **🖥️ 호스트 네이티브 해상도 적응 & 듀얼 뷰포트 모드**
  - 호스트 모니터의 네이티브 해상도(4K / 2K / 1080p / 720p)에 자동 적응하며, **`1:1` 원본 비율**과 **전체 화면 자동 맞춤**을 즉시 전환할 수 있습니다.
  - 연결 전 대역폭 및 RTT 사전 측정과 히스테리시스 상태 머신을 통해 4단계 화질을 매끄럽게 전환합니다:
    - **원본 (`Ultra`)**: 네이티브 @ 60fps, 24 Mbps (P2P 직접 연결 필수, 처리량 ≥ 28 Mbps, RTT ≤ 60 ms, 손실 ≤ 0.5%)
    - **고화질 (`High`)**: 네이티브 @ 60fps, 12 Mbps (처리량 ≥ 14 Mbps, RTT ≤ 100 ms, 손실 ≤ 1.5%)
    - **균형 (`Balanced`)**: 1080p @ 30fps, 6 Mbps (처리량 ≥ 7 Mbps, RTT ≤ 160 ms, 손실 ≤ 3.0%)
    - **부드러움 (`Smooth`)**: 720p @ 30fps, 2.5 Mbps (릴레이·저속 네트워크 폴백)
- **🛡️ Windows 시스템 서비스 상주 (잠금 화면 & UAC 제어 지원)**
  - `FreeDeskService`(`LocalSystem` 권한)와 세션 안전 캡처 에이전트 감시 프로세스를 자동 등록합니다.
  - PC 재부팅 후 로그인/잠금 화면이나 관리자 UAC 창이 뜬 상태에서도 원격 조작이 가능하며, 상단 툴바에서 `Ctrl + Alt + Del` 및 빠른 화면 잠금을 원클릭으로 전송합니다.
- **🌐 EasyTier P2P 암호화 가상 메시 네트워크**
  - `EasyTier v2.6.4` Sidecar를 내장해 동일 계정 기기들을 자동으로 격리된 암호화 가상 LAN에 연결합니다. NAT 홀 펀칭 P2P 직결을 우선 시도하며, 실패 시 핫 업데이트 가능한 공용 릴레이로 자동 전환됩니다.
- **🔑 이중 접속 모드: 무인 자동 연결 & 일회용 6자리 페어링 코드**
  - **동일 계정 무인 제어**: 이메일 OTP 또는 비밀번호로 로그인하면 재부팅 후에도 자동 온라인 상태를 유지하며 클릭 한 번으로 데스크톱을 제어합니다.
  - **일회용 6자리 페어링 코드(로그인 불필요)**: 혼동하기 쉬운 문자(`0/O/1/I/L`)를 제외한 6자리 코드를 발급(15분 유효, 1회성)하며, 연결 종료 또는 취소 시 코드와 임시 네트워크 키가 즉시 영구 파기됩니다.
- **🔒 프라이버시 투명성 & 제어 상호 배제**
  - 피제어측 로컬 마우스/키보드는 언제든 즉시 우선 사용 가능하며, 우측 하단 미니 알림 바에서 **원클릭 즉시 연결 해제**를 지원합니다.
  - **제어 상호 배제(Mutual Exclusion)**: 본 PC가 원격 제어를 받는 동안에는 다른 PC를 제어하는 기능이 자동으로 잠겨 중첩 제어 충돌을 방지합니다.
  - Cloudflare Workers + D1은 인증 및 시그널링만 처리(영상 트래픽 미경유)하며, 로컬 자격 증명은 Windows DPAPI로 보호됩니다.
- **🌍 8개국어 UI & 설치 프로그램 지원 (MiSans 폰트 내장)**
  - **简体中文, 繁體中文, English, 日本語, 한국어, Deutsch, Français, Español** 8개 언어를 완벽 지원합니다.

---

<a id="comparison"></a>
## 📊 비교

| 항목 | **SteedDesk** | 상용 원격 도구 (무료 버전) | 수동 Sunshine + Moonlight |
| :--- | :---: | :---: | :---: |
| **오픈소스 / 광고·속도 제한 없음** | ✅ GPL-3.0 | ❌ 속도·화질 제한 및 광고 | ✅ 오픈소스 (다수 구성 요소) |
| **제로 설정 간편성** | ✅ 단일 설치 파일, PIN/IP 불필요 | ✅ 간편함 | ❌ VPN·인증서·PIN 수동 설정 |
| **고주사율 & 하드웨어 가속** | ✅ DXGI + H.264 MFT + WebCodecs | ⚠️ 30fps / SD 제한 빈번 | ✅ 최대 4K/120fps |
| **잠금 화면 / UAC 제어** | ✅ `FreeDeskService` 서비스 지원 | ✅ 지원 | ⚠️ 별도 서비스 권한 설정 필요 |
| **비로그인 일회용 임시 원격** | ✅ 6자리 코드 (종료 시 즉시 파기) | ⚠️ 계정 로그인 요구 빈번 | ❌ 미지원 |
| **제어 투명성 & 보안** | ✅ 원클릭 해제·상호 배제·무영상 클라우드 | ⚠️ 클로즈드 소스 | ✅ 자체 호스팅 가능 |

---

<a id="architecture"></a>
## 🏗️ 시스템 아키텍처

```mermaid
flowchart TB
  subgraph Cloud["클라우드 제어 평면 (Cloudflare Workers + D1)"]
    API["이메일 OTP / 비밀번호 인증 · 기기 등록 · 6자리 임시 페어링 · 공용 노드 배포 (HTTPS)"]
  end

  subgraph Controller["제어측 (Windows 10/11 x64)"]
    CUI["Tauri v2 UI + WebCodecs H.264 디코더 + 플로팅 툴바"]
    CD["freedesk-daemon (LocalSystem 서비스)"]
    CET["EasyTier Sidecar (v2.6.4)"]
    CUI <-->|"Named Pipe 로컬 IPC"| CD
    CD <-->|"로컬 RPC"| CET
  end

  subgraph Host["피제어측 (Windows 10/11 x64)"]
    HUI["Tauri v2 UI + 피제어 알림 바"]
    HD["freedesk-daemon (LocalSystem 서비스)"]
    HCA["Capture Agent (DXGI / GDI + H.264 MFT + SendInput)"]
    HET["EasyTier Sidecar (v2.6.4)"]
    HUI <-->|"Named Pipe 로컬 IPC"| HD
    HD <-->|"세션 안전 슈퍼바이저"| HCA
    HD <-->|"로컬 RPC"| HET
  end

  Controller -.->|"저빈도 제어 시그널링 HTTPS (영상 미경유)"| API
  Host -.->|"저빈도 제어 시그널링 HTTPS (영상 미경유)"| API
  CET <==>|"P2P / 릴레이 암호화 메시 (EasyTier)"| HET
  CUI <==>|"H.264 영상 + 입력 패킷 (ws://가상IP:48191)"| HCA
```

---

<a id="download"></a>
## 📥 다운로드 및 설치

### 시스템 요구 사항
- **운영체제**: Windows 10 / Windows 11 (64비트 `x64`)
- **런타임**: Microsoft Edge WebView2 (Windows 11 기본 내장, Windows 10 미설치 시 설치 프로그램이 자동 안내)
- **GPU (권장)**: Media Foundation H.264 하드웨어 인코더를 지원하는 NVIDIA / Intel / AMD GPU (미지원 시 소프트웨어 인코더로 자동 폴백)

### 최신 릴리스 (`v0.1.0`)
1. [GitHub Releases](https://github.com/jiuyyds/SteedDesk/releases/latest)에서 설치 파일을 다운로드하세요 (직접 다운로드: [FreeDesk_0.1.0_x64-setup.exe](https://github.com/jiuyyds/SteedDesk/releases/latest/download/FreeDesk_0.1.0_x64-setup.exe)).
2. 설치 마법사를 실행해 언어를 선택(8개 언어 지원)하고 UAC 창에서 **예**를 클릭하면 `FreeDeskService`까지 자동으로 등록·실행됩니다.

| 파일명 | 버전 | 크기 | SHA-256 |
| :--- | :---: | :---: | :--- |
| `FreeDesk_0.1.0_x64-setup.exe` | `v0.1.0` | `30.74 MB` (`32,232,719` bytes) | `1AFDA0BA144E7ACBE3E53EF109E0E79169285AE9B2A18ED8A018FF5F3687118D` |

---

<a id="quickstart"></a>
## 🚀 빠른 시작

### 방법 1: 동일 계정 무인 자동 연결
1. 두 대의 Windows PC에 **SteedDesk**를 설치하고 실행합니다.
2. 같은 이메일(**이메일 인증번호** 또는 **비밀번호**)로 로그인하고 각 기기 이름을 확인합니다.
3. **내 기기** 목록에서 대상 PC가 녹색 온라인 상태가 되면 **데스크톱 제어**를 클릭합니다.
4. 대역폭 측정 후 1~2초 내에 네이티브 해상도 원격 화면이 열립니다.

### 방법 2: 비로그인 6자리 일회용 페어링 코드
1. 로그인 화면에서 **비로그인 임시 원격 (6자리 일회용 코드)**을 클릭합니다 (로그인 상태에서는 좌측 사이드바의 **페어링 원격** 선택).
2. **피제어측**: 6자리 페어링 코드를 생성해 상대방에게 전달합니다.
3. **제어측**: 6자리 코드를 입력하면 일회용 암호화 채널이 열리며 즉시 원격 제어가 시작됩니다.
4. **종료 시 즉시 파기**: 어느 한쪽이 연결을 끊거나 취소하면 코드와 임시 네트워크 키가 서버에서 즉시 영구 삭제됩니다.

---

<a id="build"></a>
## 🛠️ 소스에서 빌드

**사전 요구 사항**: Rust 1.80+, Node.js 20+, Windows 10/11 SDK 및 MSVC 빌드 도구.

```powershell
git clone https://github.com/jiuyyds/SteedDesk.git
Set-Location SteedDesk

npm --prefix windows/app ci

# EasyTier Sidecar 다운로드 및 freedesk-daemon + Tauri NSIS 설치 파일 일괄 빌드
.\windows\scripts\build-installer.ps1
```

빌드된 설치 파일은 `windows\app\src-tauri\target\release\bundle\nsis\*-setup.exe`에 생성됩니다.

---

<a id="selfhost"></a>
## ☁️ 제어 평면 셀프 호스팅

제어 서버는 저빈도 HTTPS 시그널링만 처리하며 화면 데이터는 전혀 거치지 않습니다. [core/server/README.md](../../server/README.md)를 참고하여 개인 Cloudflare 계정에 무료로 배포할 수 있습니다:

```powershell
Set-Location core/server
npm install
npx wrangler login
npx wrangler d1 create freedesk-db        # 출력된 database_id를 core/server/wrangler.toml에 입력
npx wrangler secret put JWT_SECRET       # 강력한 무작위 시크릿 설정
npm run db:migrate:remote
npm run deploy
```

---

<a id="roadmap"></a>
## 🗺️ 로드맵

- **V1 (구현 완료)**
  - [x] Cloudflare Workers + D1 인증(이메일 OTP / 비밀번호), 기기 등록, 공용 노드 핫 업데이트
  - [x] `freedesk-daemon` Windows `LocalSystem` 서비스 및 세션 안전 캡처 감시
  - [x] 순수 Rust `DXGI / GDI + H.264 MFT` 무PIN 스트리밍 & `WebCodecs` 하드웨어 디코딩
  - [x] EasyTier P2P 가상 LAN, 사전 대역폭 측정 및 4단계 히스테리시스 화질 적응
  - [x] 호스트 네이티브 해상도 적응, `1:1` / 전체 화면 자동 맞춤, 제어 상호 배제, 6자리 일회용 페어링
  - [x] 8개국어 UI & Windows NSIS 단일 설치 파일
- **V2 (개발 예정)**
  - [ ] 원격 오디오 스트리밍 및 피제어측 로컬 음소거
  - [ ] 모니터 미연결·전원 꺼짐 시 가상 디스플레이 자동 생성
  - [ ] macOS 클라이언트(제어·피제어 양방향) 지원
  - [ ] 클립보드 동기화 고도화 및 양방향 파일 드래그 앤 드롭 전송
  - [ ] 인앱 자동 업데이트 및 프라이버시 블랙 스크린 모드

---

## 🤝 기여하기

이슈 제보와 Pull Request를 언제든 환영합니다! PR 제출 전 `cargo check --workspace` 및 `npm --prefix windows/app run build`가 정상 통과하는지 확인해 주세요.

---

## 🙏 감사의 말

- [Tauri](https://tauri.app/) · [EasyTier](https://github.com/EasyTier/EasyTier) · [Cloudflare Workers & D1](https://workers.cloudflare.com/) · [MiSans](https://hyperos.mi.com/font) · [windows-rs](https://github.com/microsoft/windows-rs)

---

## 📄 라이선스

본 프로젝트는 **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](../../../LICENSE)** 라이선스로 배포됩니다.
관련 문서: [PRD](../PRD.md) · [아키텍처 설계](../ARCHITECTURE.md).
