# SteedDesk for iPhone 和 iPad

iPhone 与 iPad 共享一个 iOS 客户端，分别适配手机单屏布局和平板分栏布局、触控手势、外接键盘与指针。优先接入主控端，账号、配对、设备列表和串流协议复用[公共核心库](../core/README.md)。

在安装 Xcode 和对应 Rust 目标的 Mac 上，从仓库根目录执行以下命令可编译真机架构的 Rust 库。Swift 绑定和应用工程待接入。

```sh
SDKROOT="$(xcrun --sdk iphoneos --show-sdk-path)" cargo build --locked -p freedesk-core --target aarch64-apple-ios
```
