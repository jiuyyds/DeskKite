# FreeDesk — Milestone 0 核心技术验证 (PoC)

用于在实际编写 Rust Daemon 与 Tauri 客户端前，先在本地 Windows 环境验证关键底层能力：

1. [check_display.ps1](../../windows/scripts/check_display.ps1) 调用 Windows `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)` 检测当前活跃物理屏与虚拟屏数量，判断是否应自动切换到虚拟显示器。
2. `adaptive_quality.mjs`：验证虚拟局域网内突发吞吐/RTT 探测与带滞后防抖（Hysteresis）的四档画质/帧率自适应切换逻辑。
3. `sunshine_pairing_poc.mjs`：以**只读**方式探测本机运行中的 Sunshine `/serverinfo` 接口，并验证 GameStream 配对密钥派生（SHA-256 + AES-128-ECB）、`Moonlight.ini` 主机配置生成与 `moonlight-qt` 无边框命令行参数。

## 运行方式

在仓库根目录运行以下命令。

```powershell
powershell -ExecutionPolicy Bypass -File .\windows\scripts\check_display.ps1
node .\core\poc\adaptive_quality.mjs --test
node .\core\poc\sunshine_pairing_poc.mjs
```
