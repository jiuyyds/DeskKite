# FreeDesk — 技术架构设计文档 (v1.0)

## 1. 总体架构

FreeDesk 采用 **“零成本云端控制面 + 本地双进程守护架构 + 成熟开源音视频内核”** 的分层设计：

```text
+-------------------------------------------------------------------------+
|               云端控制面：Cloudflare Workers + D1 (SQLite)                |
|  - 邮箱注册/登录 (PBKDF2-SHA256) & JWT + Refresh Token 轮换               |
|  - 账号专属 EasyTier 虚拟网络凭据下发 (mesh_network_name / secret)        |
|  - 设备元数据管理 (别名、最后在线时间、允许被控、虚拟屏偏好)               |
|  - 可热更新的 EasyTier 公共节点列表 (public_nodes)                        |
|  * 仅走低频控制面 HTTPS，零画面流量、免费层永不休眠                         |
+------------------------------------+------------------------------------+
                                     | HTTPS (Control Plane Only)
                                     v
+-------------------------------------------------------------------------+
|                  本地客户端 (每台 Windows 同时具备主控 + 被控)              |
|                                                                         |
|  [用户会话层：Tauri v2 UI (Rust + Webview)]                               |
|   - 登录页 / 我的设备列表 / 系统托盘 / 设置页                             |
|   - 主控：拉起 Moonlight-Qt Portable (--display-mode borderless)        |
|   - 主控顶部自动隐藏置顶悬浮条 (画质切换 / Ctrl+Alt+Del / 延迟 / 断开)      |
|   - 被控：右下角迷你置顶提示条 ("正在被 XX 控制 [一键断开]")               |
|                                    ^                                    |
|                                    | Windows Named Pipe (本地 IPC)       |
|                                    v                                    |
|  [系统服务层：freedesk-daemon (Rust, Windows LocalSystem Service)]        |
|   - 开机自启、保活、DPAPI 凭据加密、SetThreadExecutionState 防休眠        |
|   - [组网] EasyTier Sidecar/Core + RPC 实时读取 Peer 在线/RTT/直连或中继   |
|   - [探测] 虚拟网内微突发带宽探测 + 自适应画质状态机 (带滞后防抖)           |
|   - [配对网关] 仅监听虚拟局域网 IP：校验账号签名后自动调 Apollo API 静默配对 |
|   - [显示检测] QueryDisplayConfig 检测物理屏信号，无信号时切虚拟屏应用      |
|   - [被控内核] Apollo (Sunshine 分支，LocalSystem 服务运行)               |
|       -> Session 0 切换支持锁屏/UAC；SudoVDA 虚拟屏；虚拟声卡音频重定向     |
+-------------------------------------------------------------------------+
```

---

## 2. 关键技术选型与理由

| 层级 | 选型 | 选型依据 |
| :--- | :--- | :--- |
| **云端控制面** | Cloudflare Workers + D1 | 免费层额度充足且**永不休眠**（避免 Supabase 免费版 7 天自动暂停问题），全球边缘节点延迟低。 |
| **P2P 组网层** | EasyTier (Rust) | 单文件轻量、P2P 打洞能力强、支持多节点容错与公开中继兜底；本地 RPC 可直接读取各 Peer 在线状态、RTT 与路由模式（直连/中继）。 |
| **被控推流内核** | Apollo (ClassicOldSong/Apollo) | 基于 Sunshine 的增强分支，原生内置 **SudoVDA** 动态虚拟显示器，支持 Windows `LocalSystem` 服务（锁屏/UAC 可控）及音频重定向本地静音。 |
| **主控拉流内核** | Moonlight-Qt Portable (V1 CLI 调用) | V1 通过子进程拉起 `--display-mode borderless` 快速闭环 4K/120fps 硬解低延迟串流；V2 可再评估深度嵌入 `moonlight-common-c`。 |
| **本地守护服务** | Rust Windows Service | 内存占用低，与 EasyTier 同生态，后续可平滑迁移至 macOS `launchd` 守护进程。 |
| **桌面 UI** | Tauri v2 | 安装包体积小、前端迭代快、支持多窗口（主窗口 + 顶部悬浮工具条 + 被控端右下角提醒条）。 |

---

## 3. 已识别的 4 个硬核技术坑与工程解法

### 坑 1：Moonlight-Qt 没有无头 CLI 配对 + 客户端证书管理
* **问题**：`moonlight-qt` 支持 `moonlight stream <ip> <app>` 命令行拉流，但不支持在无界面命令行下自动完成首次 PIN 配对。
* **解法**：
  1. 在客户端内随包释放 **Moonlight-Qt Portable（便携版）**，使其配置与证书固定保存在本地受控目录的 `Moonlight.ini` 与便携证书路径中。
  2. 由 **Rust 客户端**使用与便携版相同的客户端证书，直接实现标准 GameStream/Sunshine HTTP 配对握手：
     * `GET /serverinfo` 获取被控端 `uniqueid` 与 `HttpsPort`
     * `GET /pair?phrase=getservercert...` 生成随机 4 位 PIN 与 16 字节 `salt`
     * `SHA-256(salt + pin)` 取前 16 字节作为 AES-128-ECB 密钥完成 `clientchallenge` / `serverchallenge` / `pairchallenge`
  3. 仅通过 EasyTier 加密虚拟局域网向被控端 `freedesk-daemon` 发起授权请求（附带有效账号 Token），被控端验权后**自动在本地调用 Apollo `POST /api/pin` 放行**。
  4. Rust 端将已配对主机写入便携版 `Moonlight.ini`，随后直接拉起 `moonlight stream` 实现零弹窗连接。

### 坑 2：Apollo 第 2 台及以后设备默认只读权限陷阱
* **问题**：Apollo 引入了分设备权限管理：第 1 台配对设备拥有全部权限，第 2、3 台同账号设备默认仅拥有“查看画面/应用列表”权限，**无法控制键鼠与启动应用**。
* **解法**：被控端 `freedesk-daemon` 在自动放行 PIN 后，紧接着通过 Apollo 本地管理接口校验并自动为同账号已验证设备授予完整控制权限（`Launch Apps`、`Mouse Input`、`Keyboard Input`）。

### 坑 3：物理显示器关屏后的信号歧义（HDMI vs DP）
* **问题**：DP 显示器关闭电源后 Windows 会立即撤除显示路径；但部分 HDMI 显示器在待机或关机后仍保留 EDID 热插拔信号，导致操作系统仍认为物理屏幕在线，但画面实际黑屏或显卡停用采集。
* **解法**：
  1. 在 Apollo 预置两条应用入口：`Desktop`（物理屏）与 `Desktop-Virtual`（启用单应用 `Always create Virtual Display`）。
  2. 连接前由被控端 Daemon 调用 Windows `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)` 检测活跃显示路径数量与输出技术类型（区分物理接口与 `INDIRECT_WIRED` 虚拟屏）。
  3. 当检测无活跃物理屏时自动路由到 `Desktop-Virtual`；同时在设备设置提供 **“强制使用虚拟显示器”** 兜底开关，彻底解决个别 HDMI 显示器断电仍上报 EDID 的情况。

### 坑 4：网络带宽波动自适应切换与 Moonlight-Qt 不可热改码率
* **问题**：Moonlight-Qt CLI 启动后不支持在运行时无中断热修改码率或帧率，变更参数必须重连（约 1 秒黑屏闪断）。
* **解法（预探测 + 滞后状态机）**：
  1. **四档画质阶梯**：
     * `ultra`（原画）：1080p @ 60fps，20,000 Kbps（需 P2P 直连，RTT <= 60ms，实测吞吐 >= 28 Mbps）
     * `high`（高清）：1080p @ 60fps，10,000 Kbps（需吞吐 >= 14 Mbps，RTT <= 100ms）
     * `balanced`（均衡）：1080p @ 30fps，5,000 Kbps（需吞吐 >= 7 Mbps）
     * `smooth`（流畅保底）：720p @ 30fps，2,500 Kbps（中继或高丢包/弱网兜底）
  2. **连前预探测**：发起控屏前，先查 EasyTier RPC 获取路由类型（P2P / 中继）与 RTT，再通过虚拟网向被控端 Daemon 的探测端口发送短暂 TCP 突发测速（~400ms），一次选出最佳初始档位，尽量避免一连上就卡顿重连。
  3. **滞后防抖（Hysteresis）**：
     * **快速降档**：连续 3 个采样周期（如每 2 秒一次）检测到路径切为中继、RTT 恶化或可用吞吐低于当前档位要求时，立即降档并平滑重连。
     * **保守升档**：需连续多个良好周期且距上次切换已过冷却期（>= 30s）才尝试升档，防止在网络边界反复闪断重连。

---

## 4. 安全边界

1. **云端零密钥信任**：Cloudflare D1 仅存密码加盐哈希与账号级随机生成的 `mesh_network_secret`；实际音视频流走 EasyTier 虚拟内网 + Moonlight TLS 端到端加密。
2. **本地提权隔离**：Apollo 与 `freedesk-daemon` 敏感接口仅绑定 `127.0.0.1` 或经过 EasyTier 鉴权的虚拟局域网接口，不暴露到公网或普通物理局域网。
3. **被控端最高控制权**：本地 `allow_remote` 开关关闭时 Daemon 直接拒绝任何会话；控屏期间提示条常驻可见，点击即可立即终止 Apollo 会话。

---

## 5. 一次性 6 位配对码（无登录 / 已登录通用临时远控）架构

为支持无需账号登录即可完成的单次临时协助，云端控制面新增 `temp_pairings` 表与 4 个无登录态接口（若请求携带有效 Bearer Token，也会记录创建者 `created_by_user_id`）：

1. **配对码字符集**：`23456789ABCDEFGHJKLMNPQRSTUVWXYZ`（32 选 6，剔除 `0/O/1/I/L`，高可读性）。
2. **D1 表 `temp_pairings`**：保存 `code`、`status`（`waiting` / `paired` / `destroyed`）、`host_token_hash`、`controller_token_hash`、一次性隔离虚拟网凭据（`mesh_network_name = freedesk-tmp-*` + 随机 24 字节 `mesh_network_secret`）、双方设备名与虚拟 IP、过期/配对/销毁时间戳。
3. **接口契约与单次销毁保证**：
   * `POST /api/pairing/create`：生成唯一 6 位配对码、`host_token`（`fdph_*`）及一次性 `mesh` 与 `public_nodes`，状态为 `waiting`。
   * `POST /api/pairing/join`：原子更新 `WHERE code = ? AND status = 'waiting'` 防止并发重入；成功后置为 `paired` 并返回 `controller_token`（`fdpc_*`）与临时 `mesh`；任何二次加入均返回 `409 PAIRING_ALREADY_USED`。
   * `POST /api/pairing/status`：仅允许持有对应 `host_token` 或 `controller_token` 的双方轮询状态与同步虚拟 IP；超时未配对自动标记 `destroyed`。
   * `POST /api/pairing/destroy`：任意一方断开时调用，立即将 `status` 置为 `destroyed` 并清空 `mesh_network_secret`，另一方轮询即刻终止。

---

## 6. 里程碑规划

* **Milestone 0（核心链路 PoC，当前阶段）**：验证 Cloudflare Workers + D1 控制面、Windows 显示器检测、带宽自适应引擎逻辑及本机 Sunshine/Apollo 配对协议与命令行拉流生成。
* **Milestone 1（守护进程与组网闭环）**：Rust `freedesk-daemon`（Windows Service + EasyTier + 本地 Named Pipe + 自动配对网关 + 带宽探测）。
* **Milestone 2（Tauri v2 客户端与悬浮交互）**：主界面、托盘、Moonlight-Qt 集成、顶部工具条与被控提示条。
* **Milestone 3（Windows 单文件安装包与亲友内测）**：NSIS/WiX 打包、Wintun + SudoVDA 静默安装、防火墙放行与完整端到端验收。
