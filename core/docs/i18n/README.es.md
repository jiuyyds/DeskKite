<div align="center">

<img src="../../../windows/app/src-tauri/icons/icon.png" width="96" height="96" alt="SteedDesk" />

<h1>SteedDesk</h1>

<p><strong>Código abierto · Sin anuncios · Sin PIN · Escritorio remoto bidireccional Ultra-HD nativo y de baja latencia</strong></p>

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
  <a href="./README.de.md">Deutsch</a> ·
  <a href="./README.fr.md">Français</a> ·
  <strong>Español</strong>
</p>

<p>
  <a href="#download">Descargar</a> ·
  <a href="#features">Características</a> ·
  <a href="#comparison">Comparativa</a> ·
  <a href="#architecture">Arquitectura</a> ·
  <a href="#quickstart">Inicio rápido</a> ·
  <a href="#build">Compilar</a> ·
  <a href="#selfhost">Autoalojamiento</a> ·
  <a href="#roadmap">Hoja de ruta</a>
</p>

</div>

---

**SteedDesk** es un cliente de escritorio remoto bidireccional de código abierto y sin anuncios, diseñado para desarrolladores, teletrabajo y asistencia técnica para familiares y amigos. Un único instalador de Windows de `~30,7 MB` incluye tanto el rol de **Controlador como el de Host**: motor nativo de streaming H.264 en Rust puro, decodificador por hardware `WebCodecs`, red virtual cifrada P2P `EasyTier` y servicio del sistema Windows `LocalSystem` — **sin programas de streaming externos, sin redirección de puertos y sin códigos PIN de 4 dígitos**, incluso en la pantalla de bloqueo y ventanas UAC.

---

<a id="features"></a>
## ✨ Características principales

- **⚡ Motor nativo H.264 sin PIN**
  - En el host utiliza Rust puro con `DXGI Desktop Duplication` (respaldo automático con `GDI BitBlt`) y `Windows Media Foundation H.264 MFT` (prioriza codificadores GPU NVIDIA / Intel / AMD, CBR de baja latencia, 0 B-frames y ajuste dinámico de bitrate, FPS y resolución).
  - En el controlador integra decodificación por hardware `WebCodecs` en Tauri v2 e inyección precisa `SendInput`, sin necesitar Sunshine ni Moonlight externos.
- **🖥️ Resolución nativa adaptativa y doble modo de vista**
  - Se adapta automáticamente a la resolución nativa del host (4K / 2K / 1080p / 720p) y permite alternar entre **Escala `1:1`** y **Pantalla completa autoajustada**.
  - Medición previa de ancho de banda y RTT junto con máquina de estados con histéresis en 4 niveles:
    - **Ultra**: Nativo @ 60fps, 24 Mbps (requiere P2P directo, ancho de banda ≥ 28 Mbps, RTT ≤ 60 ms, pérdida ≤ 0,5 %)
    - **High**: Nativo @ 60fps, 12 Mbps (ancho de banda ≥ 14 Mbps, RTT ≤ 100 ms, pérdida ≤ 1,5 %)
    - **Balanced**: 1080p @ 30fps, 6 Mbps (ancho de banda ≥ 7 Mbps, RTT ≤ 160 ms, pérdida ≤ 3,0 %)
    - **Smooth**: 720p @ 30fps, 2,5 Mbps (respaldo para relé o redes lentas)
- **🛡️ Servicio de sistema Windows (Pantalla de bloqueo y UAC)**
  - Registra `FreeDeskService` (`LocalSystem`) con supervisor de captura seguro por sesión.
  - Permite controlar la pantalla de inicio de sesión/bloqueo y los avisos UAC de administrador tras reiniciar, incluyendo envío en un clic de `Ctrl + Alt + Supr` y bloqueo rápido.
- **🌐 Malla virtual cifrada P2P EasyTier**
  - Incluye el sidecar `EasyTier v2.6.4` para conectar automáticamente los dispositivos de la misma cuenta por P2P directo (NAT hole-punching) con respaldo automático en nodos relé públicos actualizables en caliente.
- **🔑 Doble modo de acceso: Cuenta desatendida y Código único de 6 caracteres**
  - **Misma cuenta**: acceso mediante código OTP por correo o contraseña, con reconexión automática al encender el equipo.
  - **Código de emparejamiento de un solo uso (sin registro)**: código de 6 caracteres sin ambigüedades (`2-9`, `A-Z` sin `0/O/1/I/L`, vigencia de 15 min, un solo uso). Al desconectar o cancelar, tanto el código como la red temporal se destruyen permanentemente al instante.
- **🔒 Privacidad transparente y exclusión mutua de control**
  - El ratón y teclado locales del host siempre tienen prioridad; una mini barra inferior derecha ofrece **Desconexión en un clic**.
  - **Exclusión mutua**: mientras tu equipo está siendo controlado, se bloquea automáticamente el control saliente para evitar conflictos.
  - Cloudflare Workers + D1 solo procesa señalización HTTPS (cero tráfico de vídeo en la nube); credenciales locales cifradas con Windows DPAPI.
- **🌍 Interfaz e instalador en 8 idiomas + tipografía MiSans**
  - Disponible en **简体中文, 繁體中文, English, 日本語, 한국어, Deutsch, Français, Español**.

---

<a id="comparison"></a>
## 📊 Comparativa

| Aspecto | **SteedDesk** | Herramientas comerciales (Gratis) | Sunshine + Moonlight manual |
| :--- | :---: | :---: | :---: |
| **Código abierto / Sin anuncios** | ✅ GPL-3.0 | ❌ Con límites de velocidad o anuncios | ✅ Código abierto (varias apps) |
| **Cero configuración** | ✅ Instalador único, sin PIN ni IP | ✅ Sencillo | ❌ VPN, certificados y PIN manuales |
| **Altos FPS y aceleración GPU** | ✅ DXGI + H.264 MFT + WebCodecs | ⚠️ Suele limitarse a 30fps / SD | ✅ Hasta 4K/120fps |
| **Pantalla de bloqueo y UAC** | ✅ Servicio `FreeDeskService` | ✅ Soportado | ⚠️ Configuración manual de permisos |
| **Código efímero sin cuenta** | ✅ 6 caracteres (destrucción inmediata) | ⚠️ Suele exigir cuenta | ❌ No integrado |
| **Privacidad y control** | ✅ Desconexión 1 clic, exclusión mutua, cero vídeo en la nube | ⚠️ Cliente cerrado | ✅ Autoalojado |

---

<a id="architecture"></a>
## 🏗️ Arquitectura

```mermaid
flowchart TB
  subgraph Cloud["Plano de control en la nube (Cloudflare Workers + D1)"]
    API["Auth OTP / Contraseña · Registro de equipos · Emparejamiento 6 car. · Nodos públicos (HTTPS)"]
  end

  subgraph Controller["Controlador (Windows 10/11 x64)"]
    CUI["UI Tauri v2 + Decodificador WebCodecs H.264 + Barra flotante"]
    CD["freedesk-daemon (Servicio LocalSystem)"]
    CET["Sidecar EasyTier (v2.6.4)"]
    CUI <-->|"Named Pipe IPC local"| CD
    CD <-->|"RPC local"| CET
  end

  subgraph Host["Host (Windows 10/11 x64)"]
    HUI["UI Tauri v2 + Barra de aviso inferior"]
    HD["freedesk-daemon (Servicio LocalSystem)"]
    HCA["Capture Agent (DXGI / GDI + H.264 MFT + SendInput)"]
    HET["Sidecar EasyTier (v2.6.4)"]
    HUI <-->|"Named Pipe IPC local"| HD
    HD <-->|"Supervisor seguro por sesión"| HCA
    HD <-->|"RPC local"| HET
  end

  Controller -.->|"Solo señalización HTTPS (Cero vídeo)"| API
  Host -.->|"Solo señalización HTTPS (Cero vídeo)"| API
  CET <==>|"Malla cifrada P2P / Relé (EasyTier)"| HET
  CUI <==>|"Vídeo H.264 + Entrada (ws://IPMesh:48191)"| HCA
```

---

<a id="download"></a>
## 📥 Descarga e instalación

### Requisitos del sistema
- **SO**: Windows 10 / Windows 11 (`x64`)
- **Runtime**: Microsoft Edge WebView2 (preinstalado en Windows 11; configurado automáticamente en Windows 10)
- **GPU (Recomendado)**: GPU NVIDIA / Intel / AMD compatible con Media Foundation H.264 (respaldo por software automático)

### Última versión (`v0.1.0`)
1. Descarga el instalador desde [GitHub Releases](https://github.com/jiuyyds/SteedDesk/releases/latest) (enlace directo: [FreeDesk_0.1.0_x64-setup.exe](https://github.com/jiuyyds/SteedDesk/releases/latest/download/FreeDesk_0.1.0_x64-setup.exe)).
2. Ejecuta el asistente, elige tu idioma (8 idiomas) y acepta el aviso UAC pulsando **Sí** para instalar la aplicación y registrar `FreeDeskService`.

| Archivo | Versión | Tamaño | SHA-256 |
| :--- | :---: | :---: | :--- |
| `FreeDesk_0.1.0_x64-setup.exe` | `v0.1.0` | `30.74 MB` (`32,232,719` bytes) | `1AFDA0BA144E7ACBE3E53EF109E0E79169285AE9B2A18ED8A018FF5F3687118D` |

---

<a id="quickstart"></a>
## 🚀 Inicio rápido

### Modo 1: Control desatendido con la misma cuenta
1. Instala y abre **SteedDesk** en ambos PCs con Windows.
2. Inicia sesión con el mismo correo (**código OTP** o **contraseña**) y confirma el nombre de cada equipo.
3. Cuando el equipo aparezca en verde en **Mis dispositivos**, pulsa **Controlar escritorio**.

### Modo 2: Código de 6 caracteres de un solo uso (sin iniciar sesión)
1. En la pantalla de acceso haz clic en **Emparejamiento invitado (código de 6 caracteres)** (o en **Control por código** en la barra lateral si ya iniciaste sesión).
2. **Host**: genera el código de 6 caracteres y compártelo.
3. **Controlador**: introduce el código para iniciar la sesión cifrada efímera. Al desconectar, el código y las claves temporales se destruyen de inmediato.

---

<a id="build"></a>
## 🛠️ Compilar desde el código fuente

**Requisitos previos**: Rust 1.80+, Node.js 20+, Windows 10/11 SDK y MSVC Build Tools.

```powershell
git clone https://github.com/jiuyyds/SteedDesk.git
Set-Location SteedDesk

npm --prefix windows/app ci

# Descarga los sidecars de EasyTier y compila freedesk-daemon + instalador NSIS de Tauri
.\windows\scripts\build-installer.ps1
```

El instalador se generará en `windows\app\src-tauri\target\release\bundle\nsis\*-setup.exe`.

---

<a id="selfhost"></a>
## ☁️ Autoalojamiento del plano de control

El plano de control solo gestiona señalización HTTPS ligera. Despliégalo gratis en tu cuenta de Cloudflare Workers + D1 (consulta [core/server/README.md](../../server/README.md)):

```powershell
Set-Location core/server
npm install
npx wrangler login
npx wrangler d1 create freedesk-db        # Copia el database_id en core/server/wrangler.toml
npx wrangler secret put JWT_SECRET       # Define una clave secreta aleatoria robusta
npm run db:migrate:remote
npm run deploy
```

---

<a id="roadmap"></a>
## 🗺️ Hoja de ruta

- **V1 (Publicado)**
  - [x] Autenticación en Cloudflare Workers + D1 (OTP / contraseña), registro de equipos y nodos públicos dinámicos
  - [x] Servicio Windows `freedesk-daemon` (`LocalSystem`) y supervisor de captura seguro por sesión
  - [x] Streaming nativo en Rust `DXGI / GDI + H.264 MFT` sin PIN y decodificación `WebCodecs`
  - [x] Malla P2P EasyTier, prueba de ancho de banda previa y 4 niveles adaptativos con histéresis
  - [x] Resolución nativa adaptativa, modo `1:1` / pantalla completa, exclusión mutua y código único de 6 caracteres
  - [x] Interfaz en 8 idiomas e instalador NSIS para Windows
- **V2 (Planificado)**
  - [ ] Streaming de audio remoto con silencio local en el host
  - [ ] Creación automática de pantalla virtual en equipos sin monitor conectado
  - [ ] Cliente macOS (controlador y host)
  - [ ] Portapapeles mejorado y transferencia bidireccional de archivos mediante arrastrar y soltar
  - [ ] Actualizador automático integrado y modo de pantalla negra privada

---

## 🤝 Contribuir

¡Se agradecen Issues y Pull Requests! Antes de enviar un PR, verifica que `cargo check --workspace` y `npm --prefix windows/app run build` finalicen sin errores.

---

## 🙏 Agradecimientos

- [Tauri](https://tauri.app/) · [EasyTier](https://github.com/EasyTier/EasyTier) · [Cloudflare Workers & D1](https://workers.cloudflare.com/) · [MiSans](https://hyperos.mi.com/font) · [windows-rs](https://github.com/microsoft/windows-rs)

---

## 📄 Licencia

Distribuido bajo la licencia **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](../../../LICENSE)**.
Documentación adicional: [PRD](../PRD.md) · [Arquitectura](../ARCHITECTURE.md).
