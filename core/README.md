# SteedDesk 公共核心库

`freedesk-core` 是各端共用的 Rust 库。仓库根目录默认只构建这个包。客户端从当前分支直接引用源码，协议、设备模型或连接流程的改动只需在这里维护一份。

| 模块 | 职责 |
| --- | --- |
| `api`、`model` | 账号、设备、网络引导、配对与心跳 API，显示器、网络节点和连接结果 |
| `session`、`mesh` | 临时协助角色和状态、虚拟地址分配、EasyTier 节点信息解析 |
| `connection`、`adaptive` | 主机能力检查、延迟与带宽探测、初始画质选择 |
| `protocol` | 串流协商、控制消息、键鼠数据包、视频帧、码率调整和画面缩放 |
| `pairing` | 保留早期 GameStream 兼容工具。当前六位码配对使用 `api` 和 `session` |

Rust 工作区成员在 `[dependencies]` 下使用 `freedesk-core.workspace = true`。独立工程通过相对路径引用此目录。macOS 和 iOS 通过 [Apple 桥接库](../apple/Rust/Bridge/) 复用账号、配对、地址分配、探测和画质策略。

在仓库根目录验证公共库和协议兼容性。

```sh
cargo build --locked -p freedesk-core
cargo test --locked -p freedesk-core
```

[服务端](server/README.md) 有独立的 npm 依赖和部署流程。服务端、原型脚本及平台代码均不随 Rust 库打包。参见[平台边界与互通流程](docs/ARCHITECTURE.md)。
