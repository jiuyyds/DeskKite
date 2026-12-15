# SteedDesk for macOS

此目录预留给 macOS 主控端和被控端。后续在这里实现窗口、系统授权、网络接入、屏幕采集、编解码和键鼠适配。账号、配对、连接探测及串流消息统一使用[公共核心库](../core/README.md)。

目前可从仓库根目录运行 `cargo build --locked -p freedesk-core` 验证 macOS 核心库。尚未建立 macOS 应用工程。
