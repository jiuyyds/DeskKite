<div align="center">

<img src="../../../windows/app/src-tauri/icons/icon.png" width="96" height="96" alt="SteedDesk" />

<h1>SteedDesk</h1>

<p><strong>Quelloffen · Werbefrei · Ohne PIN · Nativer Ultra-HD-Remote-Desktop mit niedriger Latenz</strong></p>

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
  <a href="./README.ko.md">한국어</a> ·
  <strong>Deutsch</strong> ·
  <a href="./README.fr.md">Français</a> ·
  <a href="./README.es.md">Español</a>
</p>

<p>
  <a href="#download">Download</a> ·
  <a href="#features">Funktionen</a> ·
  <a href="#comparison">Vergleich</a> ·
  <a href="#architecture">Architektur</a> ·
  <a href="#quickstart">Schnellstart</a> ·
  <a href="#build">Selbst kompilieren</a> ·
  <a href="#selfhost">Self-Hosting</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

</div>

---

**SteedDesk** ist ein quelloffener, werbefreier, bidirektionaler Remote-Desktop-Client für Entwickler, Homeoffice und unkomplizierten Support für Familie und Freunde. Ein einziges `~30,7 MB` großes Windows-Installationsprogramm vereint **Controller und Host**: eine reine Rust-H.264-Streaming-Engine, einen hardwarebeschleunigten `WebCodecs`-Viewer, verschlüsseltes `EasyTier`-P2P-Mesh-Networking und einen `LocalSystem`-Windows-Dienst — **ohne externe Streaming-Tools, ohne Portweiterleitung und ohne 4-stellige PIN-Codes**, selbst auf dem Sperrbildschirm und bei UAC-Dialogen.

---

<a id="features"></a>
## ✨ Hauptfunktionen

- **⚡ Native H.264-Streaming-Engine ohne PIN**
  - Host-seitig arbeitet reines Rust mit `DXGI Desktop Duplication` (automatischer `GDI BitBlt`-Fallback) und `Windows Media Foundation H.264 MFT` (bevorzugt NVIDIA / Intel / AMD GPU-Hardware-Encoder, Low-Latency-CBR, 0 B-Frames, dynamische Anpassung von Bitrate/FPS/Auflösung).
  - Controller-seitig nutzt die Tauri-v2-App `WebCodecs`-Hardware-Dekodierung und präzise `SendInput`-Eingaben — ohne externes Moonlight/Sunshine und ohne PIN-Eingabe.
- **🖥️ Host-adaptive native Auflösung & zwei Ansichtsmodi**
  - Passt sich automatisch der nativen Monitorauflösung des Hosts an (4K / 2K / 1080p / 720p) und bietet einen direkten Wechsel zwischen **`1:1`-Originalgröße** und **Vollbild-Auto-Fit**.
  - Bandbreiten- und RTT-Vorabmessung vor dem Verbindungsaufbau sowie eine Hysterese-Zustandsmaschine schalten nahtlos zwischen 4 Qualitätsstufen:
    - **Ultra**: Nativ @ 60fps, 24 Mbps (P2P direkt erforderlich, Durchsatz ≥ 28 Mbps, RTT ≤ 60 ms, Paketverlust ≤ 0,5 %)
    - **High**: Nativ @ 60fps, 12 Mbps (Durchsatz ≥ 14 Mbps, RTT ≤ 100 ms, Verlust ≤ 1,5 %)
    - **Balanced**: 1080p @ 30fps, 6 Mbps (Durchsatz ≥ 7 Mbps, RTT ≤ 160 ms, Verlust ≤ 3,0 %)
    - **Smooth**: 720p @ 30fps, 2,5 Mbps (Relay-/Schwachnetz-Fallback)
- **🛡️ Windows-Systemdienst (Sperrbildschirm & UAC)**
  - Registriert `FreeDeskService` (`LocalSystem`) samt sitzungssicherem Capture-Agent-Supervisor.
  - Ermöglicht Fernzugriff nach Neustarts direkt auf dem Anmelde-/Sperrbildschirm sowie auf Administrator-UAC-Abfragen inkl. `Strg + Alt + Entf` und Schnellsperre.
- **🌐 EasyTier P2P-verschlüsseltes virtuelles LAN**
  - Bündelt `EasyTier v2.6.4` für automatisches NAT-Hole-Punching (P2P) mit dynamisch aktualisierbarem öffentlichen Relay-Fallback sowie Echtzeit-RTT- und Verbindungsanzeige.
- **🔑 Zwei Zugriffsmodi: Unbeaufsichtigtes Konto & Einmal-6-Zeichen-Code**
  - **Gleiches Konto**: Anmeldung per E-Mail-OTP oder Passwort; Geräte erscheinen nach dem Booten automatisch online.
  - **Einmaliger 6-Zeichen-Pairing-Code (auch ohne Login)**: Eindeutiger Code ohne verwechselbare Zeichen (`0/O/1/I/L`, 15 Min. gültig, einmalig). Beim Trennen oder Abbrechen werden Code und temporärer Netzwerkschlüssel sofort dauerhaft gelöscht.
- **🔒 Datenschutz & gegenseitige Steuerungssperre**
  - Lokale Maus und Tastatur behalten immer Vorrang; eine permanente Mini-Leiste unten rechts erlaubt das **Trennen mit einem Klick**.
  - **Steuerungs-Ausschluss (Mutual Exclusion)**: Während der eigene PC ferngesteuert wird, sind ausgehende Steuerungen automatisch gesperrt.
  - Cloudflare Workers + D1 verarbeitet ausschließlich HTTPS-Signalisierung (keine Videodaten über die Cloud); lokale Zugangsdaten werden via Windows DPAPI geschützt.
- **🌍 8 Sprachen in UI & Installer + MiSans-Schriftart**
  - Vollständig lokalisiert in **简体中文, 繁體中文, English, 日本語, 한국어, Deutsch, Français, Español**.

---

<a id="comparison"></a>
## 📊 Vergleich

| Merkmal | **SteedDesk** | Kommerzielle Tools (Gratis) | Manuelles Sunshine + Moonlight |
| :--- | :---: | :---: | :---: |
| **Open Source / Keine Werbung** | ✅ GPL-3.0 | ❌ Oft gedrosselt oder mit Werbung | ✅ Open Source (mehrere Tools) |
| **Zero-Config-Erlebnis** | ✅ Ein Installer, ohne PIN/IP | ✅ Einfach | ❌ Manuelles VPN, Zertifikate, PIN |
| **Hohe FPS & Hardware-Encoding** | ✅ DXGI + H.264 MFT + WebCodecs | ⚠️ Oft auf 30fps / SD begrenzt | ✅ Bis zu 4K/120fps |
| **Sperrbildschirm & UAC** | ✅ `FreeDeskService` (`LocalSystem`) | ✅ Unterstützt | ⚠️ Manuelle Dienstkonfiguration |
| **Gast-Pairing ohne Login** | ✅ 6-Zeichen-Einmalcode | ⚠️ Meist Konto erforderlich | ❌ Nicht integriert |
| **Transparenz & Datenschutz** | ✅ 1-Klick-Abbruch, Ausschlusslogik, kein Cloud-Video | ⚠️ Closed Source | ✅ Selbst gehostet |

---

<a id="architecture"></a>
## 🏗️ Architektur

```mermaid
flowchart TB
  subgraph Cloud["Cloud-Kontrollebene (Cloudflare Workers + D1)"]
    API["E-Mail-OTP / Passwort-Auth · Geräteregister · 6-Zeichen-Pairing · Öffentliche Nodes (HTTPS)"]
  end

  subgraph Controller["Controller (Windows 10/11 x64)"]
    CUI["Tauri v2 UI + WebCodecs H.264 Decoder + Overlay-Leiste"]
    CD["freedesk-daemon (LocalSystem-Dienst)"]
    CET["EasyTier Sidecar (v2.6.4)"]
    CUI <-->|"Named Pipe Lokales IPC"| CD
    CD <-->|"Lokales RPC"| CET
  end

  subgraph Host["Host (Windows 10/11 x64)"]
    HUI["Tauri v2 UI + Hinweis-Leiste unten rechts"]
    HD["freedesk-daemon (LocalSystem-Dienst)"]
    HCA["Capture Agent (DXGI / GDI + H.264 MFT + SendInput)"]
    HET["EasyTier Sidecar (v2.6.4)"]
    HUI <-->|"Named Pipe Lokales IPC"| HD
    HD <-->|"Sitzungssicherer Supervisor"| HCA
    HD <-->|"Lokales RPC"| HET
  end

  Controller -.->|"Nur HTTPS-Signalisierung (Keine Videodaten)"| API
  Host -.->|"Nur HTTPS-Signalisierung (Keine Videodaten)"| API
  CET <==>|"P2P / Relay Verschlüsseltes Mesh (EasyTier)"| HET
  CUI <==>|"H.264 Video + Eingabepakete (ws://MeshIP:48191)"| HCA
```

---

<a id="download"></a>
## 📥 Download & Installation

### Systemvoraussetzungen
- **OS**: Windows 10 / Windows 11 (`x64`)
- **Laufzeit**: Microsoft Edge WebView2 (unter Windows 11 vorinstalliert; unter Windows 10 automatisch eingerichtet)
- **GPU (Empfohlen)**: NVIDIA / Intel / AMD GPU mit Media Foundation H.264 Hardware-Encoder (Software-Fallback vorhanden)

### Aktuelle Version (`v0.1.0`)
1. Installer unter [GitHub Releases](https://github.com/jiuyyds/SteedDesk/releases/latest) herunterladen (Direktlink: [FreeDesk_0.1.0_x64-setup.exe](https://github.com/jiuyyds/SteedDesk/releases/latest/download/FreeDesk_0.1.0_x64-setup.exe)).
2. Setup starten, Sprache wählen (8 Sprachen), UAC mit **Ja** bestätigen — `FreeDeskService` wird automatisch installiert und gestartet.

| Datei | Version | Größe | SHA-256 |
| :--- | :---: | :---: | :--- |
| `FreeDesk_0.1.0_x64-setup.exe` | `v0.1.0` | `30.74 MB` (`32,232,719` bytes) | `1AFDA0BA144E7ACBE3E53EF109E0E79169285AE9B2A18ED8A018FF5F3687118D` |

---

<a id="quickstart"></a>
## 🚀 Schnellstart

### Modus 1: Unbeaufsichtigter Zugriff über dasselbe Konto
1. **SteedDesk** auf beiden Windows-PCs installieren und starten.
2. Mit derselben E-Mail-Adresse (per **E-Mail-OTP** oder **Passwort**) anmelden und Gerätenamen vergeben.
3. Sobald der Ziel-PC unter **Meine Geräte** grün als online erscheint, auf **Desktop steuern** klicken.

### Modus 2: Einmaliger 6-Zeichen-Code ohne Anmeldung
1. Auf dem Login-Screen **Gast-Pairing (6-Zeichen-Code)** wählen (oder angemeldet links zu **Code-Fernsteuerung** wechseln).
2. **Host**: 6-Zeichen-Code generieren und weitergeben.
3. **Controller**: Code eingeben, um sofort eine isolierte Einmalsitzung aufzubauen. Nach dem Trennen werden Code und temporärer Schlüssel sofort dauerhaft gelöscht.

---

<a id="build"></a>
## 🛠️ Aus dem Quellcode kompilieren

**Voraussetzungen**: Rust 1.80+, Node.js 20+, Windows 10/11 SDK mit MSVC Build Tools.

```powershell
git clone https://github.com/jiuyyds/SteedDesk.git
Set-Location SteedDesk

npm --prefix windows/app ci

# Lädt EasyTier Sidecars und kompiliert freedesk-daemon + Tauri NSIS Installer
.\windows\scripts\build-installer.ps1
```

Ausgabepfad: `windows\app\src-tauri\target\release\bundle\nsis\*-setup.exe`.

---

<a id="selfhost"></a>
## ☁️ Kontrollebene selbst hosten

Die Kontrollebene verarbeitet nur leichte HTTPS-Signale. Sie lässt sich kostenlos in Ihrem eigenen Cloudflare-Konto betreiben (siehe [core/server/README.md](../../server/README.md)):

```powershell
Set-Location core/server
npm install
npx wrangler login
npx wrangler d1 create freedesk-db        # database_id in core/server/wrangler.toml eintragen
npx wrangler secret put JWT_SECRET       # Starkes Zufalls-Secret setzen
npm run db:migrate:remote
npm run deploy
```

---

<a id="roadmap"></a>
## 🗺️ Roadmap

- **V1 (Fertiggestellt)**
  - [x] Cloudflare Workers + D1 Auth (E-Mail-OTP / Passwort), Geräteregister & Public-Node-Updates
  - [x] `freedesk-daemon` Windows-`LocalSystem`-Dienst & sitzungssicherer Capture-Supervisor
  - [x] Reines Rust `DXGI / GDI + H.264 MFT`-Streaming ohne PIN & `WebCodecs`-Dekodierung
  - [x] EasyTier P2P-Mesh, Bandbreiten-Vorabtest & 4-stufige Hysterese-Qualitätsanpassung
  - [x] Host-adaptive native Auflösung, `1:1`/Vollbild-Auto-Fit, Steuerungs-Ausschluss & 6-Zeichen-Pairing
  - [x] 8-Sprachen-UI & Windows NSIS Installer
- **V2 (Geplant)**
  - [ ] Remote-Audio-Streaming mit lokalem Host-Mute
  - [ ] Automatische Erstellung virtueller Displays ohne angeschlossenen Monitor
  - [ ] macOS-Client (Controller & Host)
  - [ ] Erweiterte Zwischenablage & bidirektionale Drag-and-Drop-Dateiübertragung
  - [ ] In-App-Auto-Updater & Datenschutz-Schwarzbildschirm

---

## 🤝 Mitwirken

Issues und Pull Requests sind herzlich willkommen! Bitte prüfen Sie vorab `cargo check --workspace` und `npm --prefix windows/app run build`.

---

## 🙏 Danksagungen

- [Tauri](https://tauri.app/) · [EasyTier](https://github.com/EasyTier/EasyTier) · [Cloudflare Workers & D1](https://workers.cloudflare.com/) · [MiSans](https://hyperos.mi.com/font) · [windows-rs](https://github.com/microsoft/windows-rs)

---

## 📄 Lizenz

Lizenziert unter der **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](../../../LICENSE)**.
Weitere Dokumente: [PRD](../PRD.md) · [Architekturdesign](../ARCHITECTURE.md).
