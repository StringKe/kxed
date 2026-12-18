# 验证仓库规则和发布包

改检查逻辑时运行规则测试和受影响的行为用例。改包导出、依赖或宏时，另用消费者工程验证打包后的接口。

[推送钩子](../../tools/xtask/README.md#推送前快检)按[推送规则](../../AGENTS.md)选择检查。纯文档只跑严格文档检查。改动 `xtask` 源码时，钩子检查改动的 Rust 文件格式，并对 `xtask` 运行编译检查。

## 1. 代码形状与零环境进程门禁

```bash
cargo test --locked -p xtask
cargo xtask code-shape
cargo xtask manifest-check
cargo xtask docs-check --strict-prose
cargo xtask default-process-smoke
```

| 命令 | 验证对象与通过判据 |
| --- | --- |
| `cargo test --locked -p xtask` | 运行 `xtask` 自身的规则单测与回归用例 |
| `cargo xtask code-shape` | 扫描受跟踪及未忽略的代码与配置文件。检查文件行数、注释、模块布局、测试等待、SQL 隔离、Livecell 样式和 SolidJS 版本 |
| `cargo xtask manifest-check` | 核对工作区依赖、发布版本、依赖方向与 [`procedure-host` 使用范围](../../tools/xtask/src/manifest_check/host_feature.rs) |
| `cargo xtask docs-check --strict-prose` | 核对链接、锚点、配置键、名称和消费者清单，并检查重复内容及段落长度 |
| `cargo xtask default-process-smoke` | 启动零配置真实应用进程，验证默认监听端口、全协议往返与 SIGTERM 优雅退出（见 [runtime 说明](../runtime/README.md)） |

[行数规则](../../tools/xtask/src/code_shape/mod.rs)按物理行计。普通文件上限 350 行，识别为测试的文件上限 500 行，例如 `tests/` 下的文件、`tests.rs`、`*_tests.rs` 和 `*.test.ts`。`Cargo.toml` 不受文件行数限制。连续注释通常最多 3 行。触及上限时按职责拆分，文件名使用业务含义。

## 2. 发布包外部消费者门禁（`package`）

```bash
cargo xtask package
```

`cargo xtask package` 按以下三步验证发布包脱离工作区后的独立可用性：

1. 核对工作区发布包的 `documentation` 和 `readme`，将可发布包和第 0 层依赖打包为 `.crate` 归档。
2. 增量解包至 `target/package-consumers/crates`（保留未变文件 mtime 并共享 `target` 目录避免重复编译）。
3. 为 `tests/repo/fixtures/` 下的每个消费者工程独立生成锁文件并运行 `cargo run --locked --quiet`。本地依赖映射指向解包目录，消费者不会继承仓库的第三方源码补丁。

排查时按[消费者构建流程](../../tools/xtask/src/package/consumers.rs)区分归档缺文件、外部依赖解析失败和运行断言失败。修改 `fixtures/` 中的源工程后重跑，避免直接改生成的副本。通过该检查可以证明本地归档供外部工程使用，不代表版本已经发布到 crates.io。

`cargo xtask docs-check` 核对下表与消费者工程目录是否一致。

| 消费者工程 | 依赖组合方式 | 验证的核心契约 |
| --- | --- | --- |
| [`package-consumer`](fixtures/package-consumer) | 仅依赖 `kxed`（开启安全、授权、缓存、Redis、SeaORM、检索与 Fly 等特性） | 默认装配 `TestApp` 生命周期、HTTP 路由、`#[event]`、`#[task]`、`#[kxed::main]` 与 Fly 类型导出 |
| [`official-plugin-consumer`](fixtures/official-plugin-consumer) | 直接依赖官方插件包（认证、缓存、数据库、安全和会话） | `PluginHarness` 下多插件协作，以及缺失 `redis`/`database` 配置段时的启动期 fail-closed |
| [`direct-plugin-consumer`](fixtures/direct-plugin-consumer) | 直接依赖 `kxed-core`、`kxed-livecell` 与 `kxed-plugins`（不经 facade） | 自建 `PluginManager` 注入 `ProcessTopology`、组合第三方插件，并驱动 Livecell 挂载与 morph |
| [`renamed-facade-consumer`](fixtures/renamed-facade-consumer) | 将 `kxed` 依赖重命名为 `backend` | 验证 `#[event]`、`#[on]`、`#[task]`、`#[dispatch]` 与 `#[backend::main]` 在包重命名后宏展开与运行正常 |
| [`ws-plugin-consumer`](fixtures/ws-plugin-consumer) | 仅依赖最小契约内核 `kxed-core` | 第三方插件同时挂载 HTTP 路由与 `WsRoutes`、拦截保留探针路径，并接入原生 axum 服务完成 WS 往返 |
| [`fly-consumer`](fixtures/fly-consumer) | 直接依赖 `kxed-livecell` | 基于自定义只读服务挂载 Fly 列表与详情页，证明应用层包可脱离宿主独立渲染 |
| [`fly-seaorm-consumer`](fixtures/fly-seaorm-consumer) | 直接依赖 `kxed-livecell`（`storage-sqlite`） | 验证标准 CRUD、跨租户与外键篡改拦截、记录动作调用 `ProcedureRunner` 及一对多/多对多关联操作 |
| [`task-redis-consumer`](fixtures/task-redis-consumer) | 组合 `kxed` 与 `kxed-runtime` 的 Redis 存储导出 | 验证 `RedisTaskStore` 契约、Valkey URL 校验及 `App::check_config()` 离线预检不发起真实网络连接 |
| [`redis-tls-consumer`](fixtures/redis-tls-consumer) | 仅依赖 `kxed`（开启 `redis-tls` 混编 `ring` 与 `aws-lc-rs`） | 验证双密码学后端共存且未设全局默认 `CryptoProvider` 时，`rediss://` 连接失败正常报错而不触发 rustls panic |
