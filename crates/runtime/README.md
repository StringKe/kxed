# kxed-runtime

`kxed-runtime` 是 [kxed](https://kxed.dev) 的核心运行时能力包，将六项核心能力收敛在单一 crate 中，并通过 Cargo feature 严格隔离各自依赖。

- 文档与主页: https://kxed.dev
- 源码仓库: https://github.com/StringKe/kxed
- 主入口包: https://crates.io/crates/kxed

## 能力与 Cargo Features

默认 `default = []` 不启用任何能力，按需开启对应 feature：

| Feature | 模块路径 | 说明 |
| --- | --- | --- |
| `fabric` | `kxed_runtime::fabric` | 多实例加密组网底座、成员发现（`multicast` / `storage` / `seeds`）、点对点会话与一致性放置视图 |
| `procedure` | `kxed_runtime::procedure` | `#[query]`、`#[mutation]`、`#[subscription]` 类型化过程调用与 HTTP/REST/SSE/WebSocket 传输 |
| `procedure-host` | `kxed_runtime::procedure` | 宿主 adapter 构造对外与凭据调用方能力（隐式开启 `procedure`） |
| `procedure-client` | `kxed_runtime::procedure` | 经 `RpcRouter` 将远程 procedure 转发到远端节点（隐式开启 `procedure`） |
| `task` | `kxed_runtime::task` | 有界后台任务、Cron 定时调度与 DAG 工作流 |
| `task-sql` | `kxed_runtime::task` | 任务 SQL 持久化基础层（隐式开启 `task`） |
| `task-sqlite` | `kxed_runtime::task` | 任务 SQLite 持久化驱动（隐式开启 `task-sql`） |
| `task-postgres` | `kxed_runtime::task` | 任务 PostgreSQL 持久化驱动（隐式开启 `task-sql`） |
| `task-mysql` | `kxed_runtime::task` | 任务 MySQL 持久化驱动（隐式开启 `task-sql`） |
| `task-redis` | `kxed_runtime::task` | 任务 Redis 持久化队列（隐式开启 `task`） |
| `task-redis-tls` | `kxed_runtime::task` | 任务 Redis TLS 传输支持（隐式开启 `task-redis`） |
| `event` | `kxed_runtime::event` | 类型化进程内与跨节点事件总线（隐式开启 `fabric`） |
| `presence` | `kxed_runtime::presence` | 连接在线状态、单点抢占、主题成员查询与实时状态跟踪（隐式开启 `fabric`） |
| `resident` | `kxed_runtime::resident` | 单持有者放置路由的有状态 Resident 能力（隐式开启 `fabric`） |
| `http-client` | `kxed_runtime::http_client` | 统一出站 HTTP 客户端构造器（供 `procedure-client`、`kxed-plugins` 与 ACME 共用） |
| `redis-script` | `kxed_runtime::redis_script` | 统一 Redis Lua 脚本执行器（`EVALSHA` 优先遇 `NOSCRIPT` 回退 `EVAL`） |
| `tls-client` / `tls-client-ring` / `tls-client-aws-lc-rs` | `kxed_runtime::tls_client` | 统一出站 TLS 客户端配置与明文/TLS 传输流适配器 |
| `testing` | - | 启用 `fabric`/`event`/`task` 的测试辅助接口与 `kxed-core/testing` |
| `fuzz` | - | 暴露模糊测试入口 |
| `loom` | - | 配合 `cfg(kxed_loom)` 运行并发模型检验 |
