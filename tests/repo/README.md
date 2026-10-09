# Repository code rules

`cargo xtask code-shape` 扫描 Git 已跟踪和未忽略的代码文件，强制每个文件最多 350 行、每个连续 comment block 最多 3 行。范围包括 Rust、shell、常见脚本和编译语言源码，以及 Cargo、JSON、YAML、service、env、proxy、Dockerfile、Caddyfile 和 Makefile 等可执行配置；Markdown、lockfile 和生成目录不按代码文件计数。

```bash
cargo test --locked -p xtask
cargo xtask code-shape
```

真实零环境进程的默认端口、完整协议和 SIGTERM 退出由独立运行时门禁验证：

```bash
cargo xtask default-process-smoke
```

发布包门禁把清单中的 publishable product crates 打成 `.crate`、检查 package metadata（`documentation` 指向仓库的 `docs/README.md`、`readme` 字段指向的文件存在）与 README，再解包并按内容同步到 `target/package-consumers/crates`，用 `[patch.crates-io]` 把解包路径接回 `tests/repo/fixtures/` 下的每个 consumer，逐个在 `target/package-consumers/consumers/<名字>` 里执行 `cargo generate-lockfile` 和 `cargo run --locked`。每个 consumer 是独立的 workspace 根，只用自己声明的 feature 对刚打出的 tarball 重新解析依赖。同步时内容未变的文件保留 mtime，tarball 里已没有的文件删除，consumer 共用持久的 `target/package-consumers/target` 并关闭 debuginfo，因此源码未变时不重编：

- [`package-consumer`](fixtures/package-consumer) 只声明 `kxed`（启用 `authz`、`cache`、`livecell-fly-seaorm`、`redis-*`、`seaorm-*`、`search`、`security`、`session-*`、`testing` 等 feature），经 `kxed::testing::TestApp` 验证默认 assembly 的 `App` 生命周期、HTTP route、`#[event]`、`#[task]`、`#[kxed::main]`、`kxed::task::TaskService` 与 Fly 数据服务类型导出。
- [`official-plugin-consumer`](fixtures/official-plugin-consumer) 直接依赖全部官方 plugin（`auth`、`authz`、`cache`、`redis`、`seaorm`、`security`、`session`），既用 `PluginHarness` 验证 HTTP 鉴权、授权、session 与 cache 协作，也验证缺少 `redis`、`database` 配置段时 `RedisPlugin`、`SeaOrmPlugin` 按 fail-closed 语义在 start 阶段拒绝 boot。
- [`direct-plugin-consumer`](fixtures/direct-plugin-consumer) 直接依赖 `kxed-core`、`kxed-livecell` 与 `kxed-plugin-cache`（不经 facade），直接用 `PluginManager` 注入 framework state 与 `ProcessTopology`、组合第三方 `Plugin` 实现，验证 boot、readiness、state 注入与 shutdown，以及 Livecell `LiveComponent` mount、事件分发与 morph 响应。
- [`renamed-facade-consumer`](fixtures/renamed-facade-consumer) 把 `kxed` 依赖重命名为 `backend`，验证 `#[event]`、`#[on]`（含 `AppCtx` 参数）、写在 impl 块上的 `#[task]`、`#[dispatch]`（首参 `&AppCtx`）与 `#[backend::main]` 在 facade 改名后仍能正确展开并运行。应用经 `backend::testing::TestApp` 启动，Event、Task 与 dispatch 都经 `running.app()` 返回的 `AppCtx` 发起，Task 用 `ctx.submit(task)` 的立即、`.after`、`.at` 三种提交并经 `output()` 取结果。
- [`ws-plugin-consumer`](fixtures/ws-plugin-consumer) 只依赖 `kxed-core`，验证第三方 plugin 在 kernel 之上同时注册 HTTP 路由与 WebSocket handler：`http_transform` 加 `merge_main` 挂上用 `AppCtx` 与 `AppErr` 的 HTTP handler，`WsRoutes` 注册签名为 `Fn(Ws)` 的 WebSocket handler，重复路径、`/healthz` `/readyz` `/metrics` 与 seal 之后的注册全部被拒，最后自行实现 `ConnectionSink` 把 seal 出来的 handler 挂到真实 axum server 上跑客户端往返。
- [`fly-consumer`](fixtures/fly-consumer) 直接依赖 `kxed-livecell-fly`，用自定义只读 service 挂载列表与详情页面，验证 Fly archive 能独立使用 SDUI 与 runtime，页面内容、记录链接和样式均可用。
- [`fly-seaorm-consumer`](fixtures/fly-seaorm-consumer) 直接依赖 Fly 的 `seaorm-sqlite` feature，用独立模型和数据表挂载列表与编辑页面，经 Livecell 事件调用标准 CRUD，验证跨租户查询与归属列篡改被拒绝，并执行一对多与多对多关联的列表、创建、关联、解除、pivot 查询与更新。
- [`task-redis-consumer`](fixtures/task-redis-consumer) 验证 `kxed::task::storage::RedisTaskStore` 与 `kxed_task::storage::RedisTaskStore` 满足 `TaskStore`、`RedisTaskStoreConfig::validate` 接受 Valkey URL、`TaskPlugin::with_redis_storage` 可用，以及 `tasks.storage.url` 设为 Redis URL 时 `App::new().config(loader).check_config()` 通过预检，不连接真实 Redis。
- [`redis-rustls-consumer`](fixtures/redis-rustls-consumer) 只声明 `kxed` 的 `redis-rustls` feature，facade 已编入 ring、`redis-rustls` 再编入 aws-lc-rs，验证没有进程级 rustls `CryptoProvider` 时 `RedisPlugin` 连 `rediss://` 关闭端口的 start 以连接错误失败，而不是 rustls panic。

清单与 `tests/repo/fixtures/` 的子目录由 `cargo xtask docs-check` 双向核对，新增或删除 fixture 时同步这里。

这些门禁验证真实 lifecycle 和 API 行为，不解析或断言 Rust 源代码文本。

```bash
cargo xtask package
```

需要较长说明时写入附近的 Markdown 设计文档，代码注释只保留局部 WHY。拆文件必须按职责命名，不使用无语义的数字分片。
