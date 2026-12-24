# 选择客户端与宿主

先确定页面在哪里运行，再选传输和更新方式。浏览器前端可以单独使用 npm 包。需要原生凭据、离线资源或子窗口时，再接入宿主。

| 要做什么 | 接入入口 | 由应用负责 |
| --- | --- | --- |
| 用 TypeScript 调用后端 | [生成客户端](../crates/plugins/docs/RPC-TS.md) | 从当前服务导出契约，选择 HTTP、WebSocket 或宿主传输 |
| 给 Solid 页面接入 RPC、服务端渲染或 PWA | [@kxed/solid](solid/README.md) | 传入 transport、请求上下文与更新桥 |
| 用 Fluent 文案，并在线更新文案 | [@kxed/fluent](fluent/README.md) | 提供自带文案、公钥和客户端构建号，决定检查更新的时机 |
| 挂载游戏画布、管理音频与场景资源 | [小游戏](game/README.md) | 提供资源、音频后端与场景生命周期 |
| 已有 Tauri 工程 | [kxed-tauri](tauri/README.md) | 配置命令权限，启动嵌入应用，管理窗口与退出 |
| 自行管理桌面窗口、iOS 或 Android WebView | [kxed-webview](webview/README.md) | 连接原生桥、平台凭据与资源协议 |
| 已有 Capacitor 工程 | [@kxed/capacitor](capacitor/README.md) | 集成 Swift/Kotlin 插件与 TypeScript 桥 |
| 为两个 Rust 宿主复用身份、流控、分包和回滚 | [kxed-client-core](core/README.md) | 提供可信来源、签名公钥、资源下载器与健康确认 |

服务端发布资源看 [Delivery](../crates/plugins/docs/DELIVERY.md)。浏览器资源交给 [Vite](../crates/plugins/docs/VITE.md) 和 [Web SSR](../crates/plugins/docs/WEB-SSR.md)。原生壳使用自己的资源来源和更新确认，打包时排除 Web 的 `sw.js`。

## 检查工程

Rust 客户端使用[独立工作区](Cargo.toml)，三个 crate 均为 `publish = false`。在仓库根目录执行以下命令。

```bash
cargo xtask clients check
cargo xtask clients tauri package --dry-run
cargo xtask clients webview package --dry-run
```

- `check` 核对共享依赖的版本和来源，再检查格式、Clippy、工作区测试与许可证。它需要对应桌面平台的构建工具和 `cargo-deny`。若第一步提示 `--locked` 失败，先[核对两个工作区的锁文件](#核对两个工作区的锁文件)。
- `preflight <路径>` 接受发布用 JSON 或原生资源目录。以 `cargo xtask clients preflight dist/web` 检查已构建的资源。目录中存在 `tauri.conf.json` 时也会检查该文件。开发地址、明文传输、无效的内容安全策略和原生资源中的 `sw.js` 会导致失败。
- `package` 和 `sign` 只提供[构建与签名命令计划](../tools/xtask/src/clients/package.rs)。先用 `--dry-run` 查看工作目录与参数。交付给用户前，宿主工程还要完成应用打包、签名和目标设备验证。

前端另按 [npm 包接入与发布](../docs/how-to/NPM-PACKAGES.md) 和 [Capacitor 检查](capacitor/README.md) 运行。Rust 工作区的测试不覆盖前端包和真机行为。

## 核对两个工作区的锁文件

`cargo xtask clients lock` 会先用根目录的 `Cargo.lock` **覆盖** `clients/Cargo.lock`，再按客户端清单解析全部特性。请在独立的仓库副本诊断，保留两份原锁和所有待验证的清单改动。只复制 `clients/` 会缺少它引用的本地 crate。

在副本的仓库根目录分别检查两套清单。下列命令只读取锁文件。

```bash
cargo metadata --locked --all-features --format-version 1 > /dev/null
cargo metadata --locked --all-features --format-version 1 --manifest-path clients/Cargo.toml > /dev/null
```

| 观察到的结果 | 排查方式 |
| --- | --- |
| 根工作区先失败 | 先核对根工作区的清单与根锁，确认它们来自同一版本。此时不能用根锁判断客户端依赖是否漂移 |
| 只有客户端提示需要更新锁文件 | 对照最近修改的客户端清单以及引用的本地 crate。新增依赖、启用特性或改变依赖版本都可能需要重算依赖图 |
| 两次解析都通过，`clients check` 仍报告 `diverges from Cargo.lock` | 按输出中的包名核对版本和来源。检查器只比较两个工作区中同名且处于同一兼容版本范围的包。客户端独有的依赖不会被判为漂移 |
| 下载、代理、离线缓存或目标平台工具报错 | 先恢复依赖访问或准备构建工具，再用原锁重试。仅凭这类报错无法判定锁文件过期 |

根锁可解析后，在副本里保存客户端原锁并重新派生。

```bash
before="$(mktemp -d)"
cp clients/Cargo.lock "$before/clients.lock"
cargo xtask clients lock
diff -u "$before/clients.lock" clients/Cargo.lock
```

`diff` 退出码 1 代表存在差异。逐项核对新增包、依赖边、版本、来源和校验值。若只预期增加一项依赖，却发生大批无关升级或切换来源，保留原锁并先核对根锁与版本约束。若客户端原锁本就缺失，跳过备份和比较，直接审阅新生成的文件。

确认差异后仍在副本验证，最后再决定是否将客户端锁的必要变动带回原目录。具体派生与比较规则见[客户端检查命令](../tools/xtask/src/clients/mod.rs)。

```bash
cargo metadata --locked --all-features --format-version 1 --manifest-path clients/Cargo.toml > /dev/null
cargo xtask clients check
```
