# Repository code rules

本目录定义全仓代码形状门禁与可发布 `.crate` 归档的外部消费者契约验证，统一通过 `cargo xtask code-shape`、`cargo xtask default-process-smoke` 与 `cargo xtask package` 运行。所有检查直接核对编译产物、公开 API 与真实进程行为。

## 1. 代码形状与零环境进程门禁

```bash
cargo test --locked -p xtask
cargo xtask code-shape
cargo xtask default-process-smoke
```

| 命令 | 验证对象与通过判据 |
| --- | --- |
| `cargo test --locked -p xtask` | 运行 `xtask` 自身的规则单测与回归用例 |
| `cargo xtask code-shape` | 扫描受跟踪及未忽略的代码与配置文件（Rust、Shell、JS/TS、TOML、YAML、JSON、Dockerfile、Caddyfile、systemd unit 等），强制单文件不超过 350 物理行、连续注释不超过 3 行且模块按职责命名 |
| `cargo xtask default-process-smoke` | 启动零配置真实应用进程，验证默认监听端口、全协议往返与 SIGTERM 优雅退出（见 [runtime 说明](../runtime/README.md)） |

## 2. 发布包外部消费者门禁（`package`）

```bash
cargo xtask package
```

`cargo xtask package` 按以下三步验证发布包脱离工作区后的独立可用性：

1. 将工作区全部可发布 crate 打包为 `.crate` 归档，校验 `documentation` 指向 `docs/README.md` 且 `readme` 文件存在。
2. 增量解包至 `target/package-consumers/crates`（保留未变文件 mtime 并共享 `target` 目录避免重复编译）。
3. 为 `tests/repo/fixtures/` 下的每个消费者工程独立生成锁文件并完成编译与运行。

各消费者夹具清单（由 `cargo xtask docs-check` 的 `fixtures.rs` 双向核对）如下：

| 消费者工程 | 依赖组合方式 | 验证的核心契约 |
| --- | --- | --- |
| [`package-consumer`](fixtures/package-consumer) | 仅依赖 `kxed`（开启安全、授权、缓存、Redis、SeaORM、检索与 Fly 等特性） | 默认装配 `TestApp` 生命周期、HTTP 路由、`#[event]`、`#[task]`、`#[kxed::main]` 与 Fly 类型导出 |
| [`official-plugin-consumer`](fixtures/official-plugin-consumer) | 直接依赖官方插件包（`auth`、`authz`、`cache`、`redis`、`seaorm`、`security`、`session`） | `PluginHarness` 下多插件协作，以及缺失 `redis`/`database` 配置段时的启动期 fail-closed |
| [`direct-plugin-consumer`](fixtures/direct-plugin-consumer) | 直接依赖 `kxed-core`、`kxed-livecell` 与 `kxed-plugin-cache`（不经 facade） | 自建 `PluginManager` 注入 `ProcessTopology`、组合第三方插件，并驱动 Livecell 挂载与 morph |
| [`renamed-facade-consumer`](fixtures/renamed-facade-consumer) | 将 `kxed` 依赖重命名为 `backend` | 验证 `#[event]`、`#[on]`、`#[task]`、`#[dispatch]` 与 `#[backend::main]` 在包重命名后宏展开与运行正常 |
| [`ws-plugin-consumer`](fixtures/ws-plugin-consumer) | 仅依赖最小契约内核 `kxed-core` | 第三方插件同时挂载 HTTP 路由与 `WsRoutes`、拦截保留探针路径，并接入原生 axum 服务完成 WS 往返 |
| [`fly-consumer`](fixtures/fly-consumer) | 直接依赖 `kxed-livecell-fly` | 基于自定义只读服务挂载 Fly 列表与详情页，证明应用层包可脱离宿主独立渲染 |
| [`fly-seaorm-consumer`](fixtures/fly-seaorm-consumer) | 直接依赖 `kxed-livecell-fly`（`storage-sqlite`） | 验证标准 CRUD、跨租户与外键篡改拦截、记录动作调用 `ProcedureRunner` 及一对多/多对多关联操作 |
| [`task-redis-consumer`](fixtures/task-redis-consumer) | 组合 `kxed` 与 `kxed-task` 的 Redis 存储导出 | 验证 `RedisTaskStore` 契约、Valkey URL 校验及 `App::check_config()` 离线预检不发起真实网络连接 |
| [`redis-tls-consumer`](fixtures/redis-tls-consumer) | 仅依赖 `kxed`（开启 `redis-tls` 混编 `ring` 与 `aws-lc-rs`） | 验证双密码学后端共存且未设全局默认 `CryptoProvider` 时，`rediss://` 连接失败正常报错而不触发 rustls panic |
