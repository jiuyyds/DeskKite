<div align="center">

<img src="../../../windows/app/src-tauri/icons/icon.png" width="96" height="96" alt="SteedDesk" />

<h1>SteedDesk</h1>

<p><strong>Open-source · Sans publicité · Sans code PIN · Bureau à distance bidirectionnel Ultra-HD natif à faible latence</strong></p>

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
  <strong>Français</strong> ·
  <a href="./README.es.md">Español</a>
</p>

<p>
  <a href="#download">Télécharger</a> ·
  <a href="#features">Fonctionnalités</a> ·
  <a href="#comparison">Comparatif</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#quickstart">Démarrage rapide</a> ·
  <a href="#build">Compiler</a> ·
  <a href="#selfhost">Auto-hébergement</a> ·
  <a href="#roadmap">Feuille de route</a>
</p>

</div>

---

**SteedDesk** est un client de bureau à distance open-source, sans publicité et bidirectionnel, pensé pour les développeurs, le télétravail et l'assistance à distance pour vos proches. Un unique installateur Windows d'environ `30,7 Mo` réunit les rôles **Contrôleur et Hôte** : moteur de streaming H.264 natif en Rust pur, décodeur matériel `WebCodecs`, réseau maillé chiffré P2P `EasyTier` et service système Windows `LocalSystem` — **sans logiciel tiers, sans redirection de ports et sans code PIN à 4 chiffres**, y compris sur l'écran de verrouillage et les invites UAC.

---

<a id="features"></a>
## ✨ Fonctionnalités clés

- **⚡ Moteur de streaming H.264 natif sans code PIN**
  - Côté hôte : implémentation 100 % Rust basée sur `DXGI Desktop Duplication` (repli automatique vers `GDI BitBlt`) et `Windows Media Foundation H.264 MFT` (priorité aux encodeurs matériels NVIDIA / Intel / AMD, CBR faible latence, 0 image B, reconfiguration dynamique du débit/FPS/résolution).
  - Côté contrôleur : décodage matériel `WebCodecs` intégré à Tauri v2 et injection `SendInput` de haute précision — sans Moonlight ni Sunshine externes.
- **🖥️ Résolution native adaptative & double mode d'affichage**
  - S'adapte automatiquement à la résolution native de l'hôte (4K / 2K / 1080p / 720p) avec bascule instantanée entre **Échelle `1:1`** et **Plein écran auto-ajusté**.
  - Sonde de bande passante et de RTT avant connexion + machine à états à hystérésis sur 4 paliers :
    - **Ultra** : Natif @ 60fps, 24 Mbps (P2P direct requis, débit ≥ 28 Mbps, RTT ≤ 60 ms, perte ≤ 0,5 %)
    - **High** : Natif @ 60fps, 12 Mbps (débit ≥ 14 Mbps, RTT ≤ 100 ms, perte ≤ 1,5 %)
    - **Balanced** : 1080p @ 30fps, 6 Mbps (débit ≥ 7 Mbps, RTT ≤ 160 ms, perte ≤ 3,0 %)
    - **Smooth** : 720p @ 30fps, 2,5 Mbps (repli relais / réseau faible)
- **🛡️ Service système Windows (Écran de verrouillage & UAC)**
  - Installe `FreeDeskService` (`LocalSystem`) et un superviseur de capture sécurisé par session.
  - Contrôlez l'écran de connexion/verrouillage Windows et les fenêtres UAC administrateur, avec envoi en un clic de `Ctrl + Alt + Suppr` et verrouillage rapide.
- **🌐 Réseau virtuel chiffré P2P EasyTier**
  - Sidecar `EasyTier v2.6.4` intégré : connexion P2P directe par perçage NAT entre appareils du même compte, repli automatique sur relais publics actualisables à chaud et indicateur RTT en temps réel.
- **🔑 Double mode d'accès : Compte sans surveillance & Code d'appairage à 6 caractères**
  - **Même compte** : connexion par OTP e-mail ou mot de passe, reconnexion automatique au démarrage.
  - **Code jetable à 6 caractères (sans connexion requise)** : alphabet sans ambiguïté (`2-9`, `A-Z` hors `0/O/1/I/L`, validité 15 min, usage unique). À la déconnexion ou annulation, code et clé réseau éphémère sont immédiatement détruits.
- **🔒 Transparence & exclusion mutuelle de contrôle**
  - Le clavier et la souris locaux restent toujours actifs ; une mini barre en bas à droite permet de **déconnecter en un clic**.
  - **Exclusion mutuelle** : lorsqu'un PC est en train d'être contrôlé, il verrouille automatiquement le contrôle sortant pour éviter tout conflit imbriqué.
  - Cloudflare Workers + D1 ne gère que la signalisation HTTPS (aucun flux vidéo ne passe par le cloud) ; secrets locaux protégés via Windows DPAPI.
- **🌍 Interface & installateur en 8 langues + typographie MiSans**
  - Entièrement traduit en **简体中文, 繁體中文, English, 日本語, 한국어, Deutsch, Français, Español**.

---

<a id="comparison"></a>
## 📊 Comparatif

| Critère | **SteedDesk** | Outils commerciaux (Gratuits) | Sunshine + Moonlight manuel |
| :--- | :---: | :---: | :---: |
| **Open Source / Sans publicité** | ✅ GPL-3.0 | ❌ Limites de débit, qualité ou pubs | ✅ Open source (multi-composants) |
| **Zéro configuration** | ✅ Installateur unique, sans PIN ni IP | ✅ Simple | ❌ VPN, certificats et PIN manuels |
| **Haut FPS & accélération matérielle** | ✅ DXGI + H.264 MFT + WebCodecs | ⚠️ Souvent limité à 30fps / SD | ✅ Jusqu'à 4K/120fps |
| **Écran de verrouillage & UAC** | ✅ Service `FreeDeskService` | ✅ Supporté | ⚠️ Configuration service manuelle |
| **Code éphémère sans compte** | ✅ 6 caractères (détruit à la coupure) | ⚠️ Compte souvent requis | ❌ Non inclus |
| **Confidentialité & contrôle** | ✅ Coupure 1-clic, exclusion mutuelle, zéro vidéo cloud | ⚠️ Client propriétaire | ✅ Auto-hébergé |

---

<a id="architecture"></a>
## 🏗️ Architecture

```mermaid
flowchart TB
  subgraph Cloud["Plan de contrôle Cloud (Cloudflare Workers + D1)"]
    API["Auth OTP / Mot de passe · Registre d'appareils · Appairage 6 car. · Nœuds publics (HTTPS)"]
  end

  subgraph Controller["Contrôleur (Windows 10/11 x64)"]
    CUI["UI Tauri v2 + Décodeur WebCodecs H.264 + Barre flottante"]
    CD["freedesk-daemon (Service LocalSystem)"]
    CET["Sidecar EasyTier (v2.6.4)"]
    CUI <-->|"Named Pipe IPC local"| CD
    CD <-->|"RPC local"| CET
  end

  subgraph Host["Hôte (Windows 10/11 x64)"]
    HUI["UI Tauri v2 + Barre de notification"]
    HD["freedesk-daemon (Service LocalSystem)"]
    HCA["Capture Agent (DXGI / GDI + H.264 MFT + SendInput)"]
    HET["Sidecar EasyTier (v2.6.4)"]
    HUI <-->|"Named Pipe IPC local"| HD
    HD <-->|"Superviseur de session"| HCA
    HD <-->|"RPC local"| HET
  end

  Controller -.->|"Signalisation HTTPS uniquement (Zéro média)"| API
  Host -.->|"Signalisation HTTPS uniquement (Zéro média)"| API
  CET <==>|"Maillage chiffré P2P / Relais (EasyTier)"| HET
  CUI <==>|"Flux vidéo H.264 + Entrées (ws://IPMesh:48191)"| HCA
```

---

<a id="download"></a>
## 📥 Téléchargement & Installation

### Prérequis
- **Système** : Windows 10 / Windows 11 (`x64`)
- **Runtime** : Microsoft Edge WebView2 (préinstallé sur Windows 11 ; configuré automatiquement sur Windows 10)
- **GPU (Recommandé)** : GPU NVIDIA / Intel / AMD avec encodeur matériel Media Foundation H.264 (repli logiciel automatique si absent)

### Dernière version (`v0.1.0`)
1. Téléchargez l'installateur depuis [GitHub Releases](https://github.com/jiuyyds/SteedDesk/releases/latest) (lien direct : [FreeDesk_0.1.0_x64-setup.exe](https://github.com/jiuyyds/SteedDesk/releases/latest/download/FreeDesk_0.1.0_x64-setup.exe)).
2. Lancez l'installateur, choisissez votre langue (8 langues) et cliquez sur **Oui** à l'invite UAC pour installer l'application et démarrer `FreeDeskService`.

| Fichier | Version | Taille | SHA-256 |
| :--- | :---: | :---: | :--- |
| `FreeDesk_0.1.0_x64-setup.exe` | `v0.1.0` | `30.74 MB` (`32,232,719` bytes) | `1AFDA0BA144E7ACBE3E53EF109E0E79169285AE9B2A18ED8A018FF5F3687118D` |

---

<a id="quickstart"></a>
## 🚀 Démarrage rapide

### Mode 1 : Accès sans surveillance avec le même compte
1. Installez et lancez **SteedDesk** sur les deux PC Windows.
2. Connectez-vous avec la même adresse e-mail (**OTP** ou **mot de passe**) et nommez chaque appareil.
3. Dès que l'appareil cible affiche le voyant vert dans **Mes appareils**, cliquez sur **Contrôler le bureau**.

### Mode 2 : Code d'appairage unique à 6 caractères (sans connexion)
1. Cliquez sur **Appairage invité (code à 6 caractères)** depuis l'écran de connexion (ou **Contrôle par code** dans la barre latérale).
2. **Hôte** : générez le code à 6 caractères et transmettez-le.
3. **Contrôleur** : saisissez le code pour ouvrir une session éphémère chiffrée. À la déconnexion, le code et les clés sont immédiatement détruits.

---

<a id="build"></a>
## 🛠️ Compiler depuis les sources

**Prérequis** : Rust 1.80+, Node.js 20+, SDK Windows 10/11 et outils de compilation MSVC.

```powershell
git clone https://github.com/jiuyyds/SteedDesk.git
Set-Location SteedDesk

npm --prefix windows/app ci

# Télécharge les sidecars EasyTier et compile freedesk-daemon + l'installateur NSIS Tauri
.\windows\scripts\build-installer.ps1
```

L'installateur est généré dans `windows\app\src-tauri\target\release\bundle\nsis\*-setup.exe`.

---

<a id="selfhost"></a>
## ☁️ Auto-héberger le plan de contrôle

Le plan de contrôle ne traite que la signalisation HTTPS. Déployez votre instance gratuitement sur Cloudflare Workers + D1 (voir [core/server/README.md](../../server/README.md)) :

```powershell
Set-Location core/server
npm install
npx wrangler login
npx wrangler d1 create freedesk-db        # Copiez le database_id dans core/server/wrangler.toml
npx wrangler secret put JWT_SECRET       # Définissez un secret aléatoire fort
npm run db:migrate:remote
npm run deploy
```

---

<a id="roadmap"></a>
## 🗺️ Feuille de route

- **V1 (Publiée)**
  - [x] Authentification Cloudflare Workers + D1 (OTP / mot de passe), registre d'appareils, nœuds publics dynamiques
  - [x] Service Windows `freedesk-daemon` (`LocalSystem`) & superviseur de capture sécurisé
  - [x] Streaming sans PIN en Rust pur `DXGI / GDI + H.264 MFT` & décodage matériel `WebCodecs`
  - [x] Réseau P2P EasyTier, sonde de bande passante et adaptation qualité 4 paliers par hystérésis
  - [x] Résolution native adaptative, mode `1:1` / plein écran, exclusion mutuelle & code à 6 caractères
  - [x] Interface 8 langues & installateur NSIS Windows
- **V2 (Prévue)**
  - [ ] Streaming audio distant avec coupure locale sur l'hôte
  - [ ] Création automatique d'écran virtuel si aucun moniteur n'est connecté
  - [ ] Client macOS (contrôleur & hôte)
  - [ ] Presse-papiers avancé & transfert de fichiers glisser-déposer bidirectionnel
  - [ ] Mise à jour automatique intégrée & mode écran noir confidentiel

---

## 🤝 Contribuer

Les Issues et Pull Requests sont les bienvenues ! Vérifiez avant envoi que `cargo check --workspace` et `npm --prefix windows/app run build` réussissent.

---

## 🙏 Remerciements

- [Tauri](https://tauri.app/) · [EasyTier](https://github.com/EasyTier/EasyTier) · [Cloudflare Workers & D1](https://workers.cloudflare.com/) · [MiSans](https://hyperos.mi.com/font) · [windows-rs](https://github.com/microsoft/windows-rs)

---

## 📄 Licence

Distribué sous licence **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](../../../LICENSE)**.
Documentation complémentaire : [PRD](../PRD.md) · [Architecture](../ARCHITECTURE.md).
