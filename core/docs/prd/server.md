# SteedDesk — 后台服务器端产品需求文档 (PRD)

> **所属目录**：[总纲 PRD](../PRD.md) › 后台服务器端  
> **运行架构**：Cloudflare Workers + D1 (SQLite) + R2 (对象存储) + Durable Objects (`UpdateHub`)  
> **代码位置**：`core/server/`（支持官方托管与 5 分钟私有化一键部署）  
> **当前状态**：✅ 控制面 API、实时推送中枢与运维管理 API（Admin API）已落地；🚧 持续完善管理后台前端、节点智能调度、灰度发布与安全风控

---

## 1. 定位与核心架构原则

### 1.1 系统定位
SteedDesk 后台服务器是一个**极致轻量、全球边缘低延迟、零视频流量过云**的云端控制面与运维治理平台，承担五大核心职责：
1. **身份认证与账号安全**（邮箱 OTP、密码管理、JWT + Refresh Token 轮换）
2. **设备全生命周期管理与实时信令**（硬件指纹去重、心跳状态、物理 LAN IP 交换、实时吊销踢出）
3. **组网凭据与公共节点动态下发**（账号专属 EasyTier 凭据、可热更新公共中继节点表）
4. **一次性 6 位临时配对编排**（阅后即焚状态机、跨网与局域网协同）
5. **多端版本分发与运维管理后台**（R2 制品托管、休眠 WebSocket 实时推送更新、RBAC 运维治理与可观测性）

### 1.2 核心架构约束
- **零媒体面介入**：服务端绝不接收、转发或落盘任何桌面视频流、音频流、键鼠包、剪贴板内容或远程终端输出。
- **全球边缘无服务器**：依托 Cloudflare Workers 全球边缘节点就近响应，D1 存储结构化元数据（已完成 `0001`~`0009` 9 个版本迁移），R2 托管客户端补丁与安装包，Durable Object (`UpdateHub`) 依托 **Hibernated WebSocket** 以极低成本维持全网在线设备长连接。
- **易于私有化部署**：全部依赖均在标准 Cloudflare 免费/基础额度内可运行，用户可通过 `wrangler` 在 5 分钟内部署完全独立的私有控制面。

---

## 2. 已实现核心功能需求（当前版本）

### 2.1 账号认证与密码管理体系
| 接口 | 功能与业务规则 |
| :--- | :--- |
| `POST /api/auth/otp/send` | 发送 6 位数字邮箱验证码（通过 Resend API 发信，开发环境可选回显 `dev_code`）。**加固规则**：仅在邮件发送成功后写入限频记录，防止发信异常误锁用户；返回精确 `retry_after` 冷却秒数与前端倒计时同步。 |
| `POST /api/auth/otp/verify` | 校验 OTP 验证码（限制错误尝试次数 `attempts` 与过期时间）；新邮箱自动创建账号（标记 `has_password = 0`）并自动生成账号专属 `mesh_network_name` / `mesh_network_secret`，签发 Access JWT + Refresh Token。 |
| `POST /api/auth/register` / `login` | 传统邮箱 + 密码注册/登录（加盐哈希校验）；返回用户信息（含 `has_password` 标志）与令牌对。 |
| `POST /api/auth/password/set` | **已登录 OTP 账号首次设置密码**：校验当前用户有效 OTP 后设置密码并将 `has_password` 置为 `1`。 |
| `POST /api/auth/password/change` | **已设密码修改密码**：校验旧密码后更新新密码（长度 ≥8 位）。 |
| `POST /api/auth/password/reset` | **忘记密码重置**：未登录或登录态通过邮箱 + OTP 验证重置密码。 |
| `POST /api/auth/refresh` / `logout` | Refresh Token 校验轮换与登出吊销；支持绑定 `device_id`。 |
| `GET /api/me` | 获取当前登录用户画像（`id`、`email`、`has_password`、`created_at`）。 |

### 2.2 设备治理、去重与实时吊销踢出
1. **设备注册、硬件指纹去重与单账号 6 台上限（`POST /api/devices/register`）**：
   - 接收 `device_name`、`hostname`、`os`、`machine_id`（如 Windows `MachineGuid`）、`virtual_ip`、`lan_ips` 及可选 `evict_device_id` 等字段。
   - 同一账号下若存在相同 `id` 或 `machine_id` 的历史设备记录，自动复用原设备 ID（保留其原有 `sort_order`）并刷新元数据，不占用额外名额。
   - **单账号最多绑定 6 台设备**（受 `system_settings.max_devices_per_user` 控制，默认 `6`）：当注册第 7 台新设备且未指定有效 `evict_device_id` 时，返回 `409 Conflict`（`code: "DEVICE_LIMIT_REACHED"`、`max_devices: 6`、`devices: [...]` 当前已绑定设备列表）；当携带合法 `evict_device_id` 时，原子删除被踢设备及其 Refresh Token、调用 `UpdateHub.kickDevice(evict_device_id, "evicted")` 强制其下线，并将新设备绑定至该槽位完成注册。
   - 对上报的 `lan_ips` 执行严格白名单清洗（仅保留私网 `10/8`、`172.16/12`、`192.168/16`，严格排除 EasyTier `10.144/16` 与公网地址，最多保留 8 个）。
2. **2 分钟心跳与显式下线同步**：
   - `POST /api/devices/:id/heartbeat`：客户端每 **2 分钟**上报一次在线心跳，刷新 `last_seen_at`、`is_offline = 0`、`virtual_ip`、`lan_ips`、`allow_remote` 与 `prefer_virtual_display`。
   - `POST /api/devices/:id/offline`：客户端登出或正常退出时主动标记 `is_offline = 1`，让同账号其他端立即感知离线，无需等待心跳超时。
3. **固定设备排序、拖拽重排与实时吊销踢出**：
   - `GET /api/devices`：按 `sort_order ASC, created_at ASC, id ASC` 固定顺序返回同账号下所有设备（含 `sort_order`、`lan_ips`、在线状态与上次活跃时间）。
   - `PUT /api/devices/reorder`：接收 `{ device_ids: string[] }`，校验设备归属后批量更新 `devices.sort_order = 1..N` 并返回最新有序设备列表，实现跨端一致的固定排序。
   - `PATCH /api/devices/:id`：修改设备别名、允许被控开关或虚拟显示器偏好。
   - `DELETE /api/devices/:id`：删除设备记录、吊销该设备关联的 Refresh Token，并**立即调用 `UpdateHub.kickDevice(deviceId, "deleted")`** 向目标设备长连接推送 `{"type":"device_revoked","device_id":"...","reason":"deleted"}`，强制目标客户端瞬时下线退出。

### 2.3 虚拟网引导与公共节点管理
- `GET /api/network/bootstrap`：向已认证客户端下发该账号专属的 `mesh_network_name`、`mesh_network_secret` 以及数据库中按 `priority` 排序且 `enabled = 1` 的 EasyTier 公共引导/中继节点列表（`public_nodes`），支持后台热更新节点而无需重新发版客户端。

### 2.4 一次性 6 位临时配对编排
- **字符集与安全**：32 字符无歧义集（`2-9` 与剔除 `0/O/1/I/L` 的大写字母），防人眼混淆；每个配对生成独立临时 `mesh_network_name` 与 `mesh_network_secret`，与账号网络完全隔离。
- **完整生命周期**：
  - `POST /api/pairing/create`（支持无登录与已登录）：创建 `waiting` 状态配对（默认 **15 分钟 TTL**），同步记录被控端 `host_lan_ips`、`host_virtual_ip`、`host_prefer_virtual_display`，返回 `host_token`。
  - `POST /api/pairing/join`：校验配对码仅处于 `waiting` 且未过期，原子切换为 `paired`（**单次有效，二次加入直接拒绝**），下发 `controller_token`、临时虚拟网凭据及 `host_lan_ips`（使同局域网双方无需等虚拟网收敛即可直连）。
  - `POST /api/pairing/status`：双端轮询同步状态与最新 IP（含被控端持续更新 `host_lan_ips`）。
  - `POST /api/pairing/destroy`：任意一方触发后立即置为 `destroyed`、清空 `host_lan_ips` 与临时密钥，另一端下次轮询立即感知并退出会话。

### 2.5 实时更新与长连接推送中枢（`UpdateHub` + R2）
1. **休眠 WebSocket 中枢（`GET /api/updates/ws`）**：
   - 客户端建连携带 `platform`、`arch`、`version`、`build`、`hostname`、`device_id`，Durable Object 为每条连接打上双标签：`["<platform>:<arch>", "device:<device_id>"]`。
   - 支持轻量心跳（`ping` / `pong`），空闲时由 Cloudflare 平台自动休眠，零空闲计费。
   - 具备两大实时下行能力：
     - **版本广播**：`broadcastRelease(release)` 按 `platform:arch` 标签瞬间推送 `update_available`。
     - **精准踢出**：`kickDevice(deviceId)` 按 `device:<id>` 标签精准下发 `device_revoked`。
2. **版本查询、下载与发布**：
   - `GET /api/updates/latest`：按 `platform` / `arch` 查询最新版本元数据（版本号、Build、SHA-256、文件大小、更新说明、是否强制更新、下载地址）。
   - `GET /api/updates/download/:key`：从 Cloudflare R2 流式代理下载补丁或安装包。
   - `POST /api/admin/releases/publish` & `GET /api/admin/releases/online`：供 CI/发布脚本持 `UPDATE_ADMIN_TOKEN` 自动上传制品至 R2、写入 `app_releases` 并广播推送给所有在线客户端。

### 2.6 运维管理后台 API（Admin API `/api/admin/*`）
系统已内置完整的后台运维接口体系，采用独立管理员认证（`aud: "steeddesk-admin"` JWT）与 **三级 RBAC 权限模型**（`super_admin` 超级管理员 / `operator` 运维人员 / `viewer` 只读审计员），并支持环境变量 `ADMIN_BOOTSTRAP_USER` / `ADMIN_BOOTSTRAP_PASSWORD` 首次自动初始化超管账号：

| 模块 | 已实现端点与能力 |
| :--- | :--- |
| **管理员认证与账号** | `POST /api/admin/auth/login`、`GET /api/admin/auth/me`、`POST /api/admin/auth/change-password`；超管可增删改禁用管理员账号（`/api/admin/admins`） |
| **系统总览与实时在线** | `GET /api/admin/overview`（用户数、设备数、在线数、活跃配对、发布版本、近 24h 请求与错误统计）；`GET /api/admin/online-clients`（实时查询 `UpdateHub` 在线客户端明细） |
| **流量遥测与请求审计** | `GET /api/admin/traffic`（按路由组聚合的小时级请求数、4xx/5xx 错误数、出站字节数、平均/最大延迟 `api_traffic_hourly`）；`GET/DELETE /api/admin/logs`（请求明细日志，含 IP、国家 `country`、Cloudflare 机房 `colo`、UA、耗时 `api_request_logs`） |
| **用户与设备治理** | `/api/admin/users`（分页检索、查看详情、重设密码、删除用户）；`/api/admin/devices`（检索、编辑、强制删除并触发 `kickDevice` 实时踢出） |
| **公共节点与配对管理** | `/api/admin/public-nodes`（增删改、启停、调优先级）；`/api/admin/pairings`（查看活跃/历史配对、强制销毁异常配对） |
| **版本发布与 R2 存储** | `/api/admin/releases`（版本列表、手动二次广播 `/:id/broadcast`、删除版本）；`/api/admin/r2/objects`（浏览与清理 R2 制品对象） |
| **会话、OTP 与动态配置** | `/api/admin/sessions`（查看/强制吊销用户 Refresh Token）；`/api/admin/otps`（查看/清理验证码记录）；`/api/admin/settings`（动态读写 `system_settings` 运行时配置，支持 `is_secret` 脱敏） |
| **D1 数据库只读探针** | `GET /api/admin/db/tables`、`GET /api/admin/db/tables/:table/rows`、`POST /api/admin/db/query`（供超管快速排查线上数据） |

---

## 3. 后续完善规划（Backend Roadmap）

针对后台持续演进与生产级运营需求，规划以下分阶段建设项：

### 阶段一：运维管理后台 Web Console 可视化落地（高优先级）
1. **管理后台前端站点**：基于现有 `/api/admin/*` 构建独立轻量化 Admin Web Console（可托管于 Cloudflare Pages 或 Workers 静态资产）：
   - **总览大盘**：实时在线客户端总数、按平台/架构（Windows/macOS/iOS/Linux）分布饼图、按地域（`country`/`colo`）访问热力、24h/7d API 流量与延迟/错误率趋势图。
   - **设备与用户运营台**：支持按邮箱/设备名/`machine_id`/IP 联合搜索，一键「踢出下线」「吊销全部会话」「重置密码」。
   - **版本发布与 R2 管理台**：可视化上传安装包/补丁、编辑多语言更新日志、一键触发全网/灰度推送与查看送达人数。
   - **节点与系统配置台**：可视化启停与拖拽排序 EasyTier 公共节点，动态调整限频、心跳超时、配对 TTL 等 `system_settings`。

### 阶段二：公共节点智能调度与自动巡检（高优先级）
1. **节点健康巡检（Cloudflare Cron Triggers）**：
   - 定时对 `public_nodes` 执行存活与延迟探测，连续失败自动降权或临时摘除，恢复后自动重新上线，避免单点公共节点宕机导致全网用户连接缓慢。
2. **基于地理位置的就近调度**：
   - 在 `GET /api/network/bootstrap` 中结合请求头 `request.cf.country` / `request.cf.continent` / `request.cf.colo`，优先下发与用户同区域/低延迟的公共中继节点，提升跨网打洞成功率与兜底中继速度。

### 阶段三：灰度发布与多端更新体系（中优先级）
1. **分渠道与灰度放量**：
   - 为 `app_releases` 扩展 `channel`（`stable` / `beta` / `canary`）、`rollout_percent`（0~100% 按 `device_id` 哈希稳定分桶）与 `min_os_version` 字段。
   - 支持按白名单设备/账号先行验证新版本，确认无异常后再全量推送。
2. **全平台制品与签名托管**：
   - 统一支持 Windows (`.exe` / `.zip` patch)、macOS (`.dmg` / Sparkle Appcast XML + EdDSA 签名) 与 Linux (`.deb` / `.rpm` / `.AppImage`) 产物管理与自动校验。

### 阶段四：安全风控、数据治理与高可用（中优先级）
1. **精细化限流与防刷风控**：
   - 引入基于 Cloudflare Rate Limiting / Durable Object 令牌桶的多维度限频（IP 级、邮箱级、接口级），严防 OTP 短信/邮件轰炸、撞库暴力破解与配对码枚举扫描。
2. **过期数据自动化清理（Scheduled Cron）**：
   - 每日定时清理超期 `email_otps`、已过期/已销毁超过 7 天的 `temp_pairings`、过期 `refresh_tokens` 与超过保留周期（如 30 天）的 `api_request_logs`，控制 D1 存储体量与查询性能。
3. **管理员操作审计日志与告警通知**：
   - 单独记录管理员所有写操作（删用户、踢设备、改配置、发版本、SQL 查询）至不可篡改审计表。
   - 支持配置 Webhook（飞书/钉钉/Slack/邮件）告警：5xx 错误率飙升、所有公共节点离线、新版本发布完成、高频异常登录。

### 阶段五：协作与多租户扩展（远期规划）
1. **固定好友与设备分组权限**：支持将单台设备授权给指定好友账号（区分「仅观看」「需弹窗确认」「免密全控」三种权限），支持自定义设备分组与标签。
2. **账号配额与私有化增强**：支持在 `system_settings` 配置单账号最大设备数、开放/关闭公开注册（邀请码模式，适合小团队私有化部署）及 OIDC/SSO 单点登录接入。
