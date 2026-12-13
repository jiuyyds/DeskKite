# FreeDesk

开源、无广告、高清低延迟的双向一体桌面远程控制客户端（Windows 优先，后续支持 macOS）。

## 核心特性（规划中）

- **双向一体与开机自启**：单个安装入口，系统服务常驻，支持 Windows 锁屏界面与 UAC 管理员弹窗控制。
- **同账号自动组网与在线监控**：基于 Cloudflare Workers + D1（账号/设备/节点管理）与 EasyTier P2P 虚拟组网，开机自动重连并实时查看同账号设备在线状态。
- **高清低延迟与默认免密**：基于 Apollo + Moonlight 内核，支持画质/帧率随带宽与直连/中继状态自动自适应调节；被控端随时可本地接手操作并可一键断开。
- **虚拟显示器与音频**：物理显示器关闭或无信号时自动创建虚拟显示器；默认远端出声、被控端本地静音。

## 目录结构

- [`docs/PRD.md`](docs/PRD.md) — V1 产品需求文档
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — 系统架构设计与关键坑点方案
- [`server/`](server/README.md) — Cloudflare Workers + D1 控制面后端
- [`poc/`](poc/README.md) — Milestone 0 核心技术验证脚本
