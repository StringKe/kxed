# kxed

kxed 是 Rust backend framework。HTTP、WebSocket、业务 TCP、业务 UDP、Task、Cron、Event 和 Resident 可以写在同一份业务代码中，构建为一个 binary。

一个或多个进程使用相同 API。实例共享配置指定的执行资源，由框架发现成员、分发任务并协调有状态实体。普通网络请求在接入进程执行；增加实例不需要把 handler 改成节点调用。

文档以简体中文编写，API、命令与术语保持英文。README、上手教程与运行模型另有 [英文版](docs/en/README.md)。

## 快速开始

仓库使用 Rust `1.98.1`。应用可通过 `kxed` facade 使用默认组合，也可以直接依赖 capability 与 plugin crate。kxed 还没有发布到 crates.io，应用从 git 仓库依赖它。默认组合不需要补丁表；启用 PostgreSQL 或 MySQL 的 feature 时还要照抄[依赖补丁](#依赖补丁)一节的 `[patch.crates-io]`：

```toml
[package]
name = "my-backend"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

`edition` 保留 `cargo new` 生成的 2024，已有的 edition 2021 工程照常接入，不需要改 edition；`rust-version` 写 kxed 固定的版本。发布前由 `cargo xtask readme-consumer` 在仓库外按这两个代码块原样建工程，用已推送的 commit 构建并运行。

在 `src/main.rs` 中注册 HTTP 路由：

```rust
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello from kxed\n" }));
        })
        .run()
        .await
}
```

运行：

```bash
cargo run
```

另开终端访问 `http://127.0.0.1:8080/`。第一次运行生成的 `Cargo.lock` 记下解析到的 commit，之后的构建固定在这个 commit 上，把它提交进仓库；要固定到某个 commit，给每个指向本仓库的 git 依赖与补丁项都加同一个 `rev = "<commit>"`。逐篇做下去见 [上手教程第一篇](docs/guide/01-start.md)。

仓库内可直接运行同一示例：

```bash
cargo run --locked -p kxed-example-hello
```

继续编写 WebSocket、后台任务和有状态实体，见 [上手教程](docs/guide/README.md)，每篇是一个能单独运行的工程。部署前再核对下面几项：

- 运维入口：`/healthz`、`/readyz` 和 `/metrics` 由框架保留。HTTP 绑定非回环地址时它们只在 `server.management.bind` 上应答，进程还要注册 SecurityPlugin 并声明 `security.trusted_proxy.policy`，或在不带 cookie 会话、已有其他 CSRF 措施时显式设 `server.http.allow_without_security = true`（参考网关不做 CSRF 与 Origin 校验），部署环境还要设 `KXED_ENV`，见 [SECURITY.md](SECURITY.md) 与 [运维端口](deploy/README.md#运维端口)。
- 日志：`run()` 在启动前按 `RUST_LOG`（默认 `info`）与 `KXED_LOG_FORMAT`（`text` 或 `json`）把日志写到 stdout。facade 再导出 `kxed::tracing`，应用写 `kxed::tracing::info!` 不必另外依赖 tracing。
- 配置预检：运行 `cargo run -- config check` 只校验配置、不启动，结论与退出码见 [配置预检](docs/CONFIGURATION.md#配置预检)。
- 入口：`main` 只写 `#[kxed::main] async fn main() -> kxed::Result<()>`，返回类型不能省。它自建 Tokio runtime，停机后最多再等 2 秒卡住的阻塞任务（`spawn_blocking`、`tokio::fs`、静态文件与证书读取）就退出。
- panic 隔离：应用 profile 不能设 `panic = "abort"`，handler panic 的隔离依赖 unwind。

运维命令：同一个 binary 带子命令时执行一条命令后退出。`cargo run -- --help` 列出全部命令，`cargo run -- routes` 列出路由，`cargo run -- about` 显示版本、已注册的 plugin 与监听地址，`./app down` 让全部进程进入维护模式、`./app up` 结束（经 Task 存储或 SQL 业务库 `database.url` 的共享控制行；两者都没有时写工作目录下的 `kxed-maintenance` 文件，只作用于本机，配置按多进程写时拒绝执行）；应用自己的命令用 `#[derive(Command)]` 声明，见 [运维命令教程](docs/guide/09-commands.md)。

## 功能

| 能力 | 用途 | 详细说明 |
| --- | --- | --- |
| HTTP、WebSocket、TCP、UDP | 网络请求与长连接，复用 axum、Tokio 与 tokio-util codec；业务 TCP、UDP 是具名监听，SSE 与流式 gRPC 有停机收尾，gRPC 写法见 [examples/grpc](examples/grpc/README.md) | [公开协议](docs/SPEC.md#5-http-和-websocket) |
| Task、Cron、Map、MapReduce | 即时、延时、周期与分片任务，持久状态、重试、死信、取消和恢复，队列可在运行中暂停与调整并发，同一互斥键同一时刻只执行一条；SQL 存储支持在业务事务里提交（outbox） | [Task](capabilities/task/README.md) |
| Result dispatch | 在执行进程完成类型化函数并返回结果 | [运行模型](docs/MODEL.md)、[示例](examples/result-dispatch/README.md) |
| Event、Presence | 进程订阅、经持久 Task 至少一次的 durable 订阅、连接定位、用户推送和主题广播 | [capabilities](capabilities/README.md) |
| Resident | 按业务 ID 定位串行执行的有状态实体 | [Resident](docs/RESIDENT.md) |
| Livecell | Rust 定义 UI，浏览器回传事件并更新 HTML，内置 en 与 zh-CN 文案 | [runtime](plugins/livecell/engine/README.md) |
| SDUI | 字段、表格、标准与游标分页、布局和动作组件 | [基础组件](plugins/livecell/sdui/README.md) |
| Fly | 独立 `kxed-livecell-fly` crate，组合 Resource、CRUD、关联、动作与账户 | [应用层](plugins/livecell/fly/README.md) |
| Plugin | 生命周期、配置、资源管理和 HTTP pipeline | [Plugin 指南](docs/PLUGIN.md) |

官方集成包含 Security、Session、Auth、Authz、Cache、Redis、SeaORM、Search、Notify（站内信与在线推送）、[Features](plugins/features/README.md)（功能开关与按 scope 放量）、[Settings](plugins/settings/README.md)（运行期设置，整组带版本保存，另有 Fly 设置页）、HTTP Client（调用第三方 API，失败分类与重试，测试替身 `HttpFake`）、Object Store、Templates、I18n（普通 HTTP 接口的多语言文案）、[Inspect](plugins/inspect/README.md)（最近请求的路由、耗时、SQL 语句形状与告警，在运维端口与 Fly 页面查看）与 [OpenAPI](plugins/openapi/README.md)（`router.api(routes!(..))` 一处登记路由与文档，生成 `/openapi.json` 与可选的 API 参考页）。默认不启用可选 feature；选入后由应用注册所需 plugin。feature 与配置入口见 [官方插件](plugins/README.md)。feature 写在快速开始的 git 依赖上；选了 PostgreSQL 或 MySQL 的 feature 时加上[依赖补丁](#依赖补丁)的补丁表：

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["security", "auth", "authz", "session", "livecell-fly"] }
```

## 不做的事

| 事项 | 说明 |
| --- | --- |
| crates.io 发布与版本 tag | 应用按上面的 git 依赖使用，PostgreSQL 与 MySQL feature 另加补丁表 |
| 认证相关邮件与 OIDC | 认证只有用户名、密码与可选 TOTP，没有经邮件的自助密码重置、邮箱验证与邮件 MFA；忘记密码与丢失验证器由运维用命令恢复，Fly 账户用 `fly user password` 与 `fly totp reset`，`AuthPlugin::with_accounts()` 的账户用 `auth user password` 与 `auth totp reset` |
| Windows | 不支持，见下文平台支持 |
| 托管 CI | 仓库不带 GitHub Actions workflow 与 dependabot 配置，门禁与定时验证在本机由 `cargo xtask gate` 与 `cargo xtask verify-all` 执行 |
| Event 历史与离线补收、超过 32 个活进程、GraphQL、带 fencing token 的分布式锁（Cache 的 `run_exclusive` 与底层 `try_lock` 是带持有者令牌的锁，不附 fencing token，用法见 [写一条命令](docs/guide/09-commands.md#写一条命令)） | 取舍见 [产品规格第 1.1 节](docs/SPEC.md#11-能力边界) |

## 多进程与数据

默认配置使用 loopback，适合直接运行单个进程。多实例部署配置可达的私网地址和 seeds，运行相同 binary。成员与路由属于内部 Fabric，业务 handler 不接收节点身份。Fabric 端点离开回环时必须配置 `fabric.psk`，节点间流量经 Noise 握手后加密，集群端口仍建议留在私有网络里，见 [Fabric 传输](docs/FABRIC-TRANSPORT.md#安全与可观测性)。

默认 Task assembly 持久化任务、Cron 和图执行状态。数据源由 `tasks.storage` 或 `App::task_store` 指定；没写 `tasks.storage.url`、开了 `seaorm-*` 且 `database.url` 指向 SQL 库（内存 SQLite 除外）时用业务库。共享数据库与 namespace 的实例自动分担工作。框架不按进程数量切换数据库；业务副作用由 handler 使用业务键保证幂等。配置见 [配置参考](docs/CONFIGURATION.md)，恢复语义见 [Task 存储协议](capabilities/task/STORAGE.md)。

从一个进程扩到跨主机的多个进程，除了 Fabric 地址还要换掉进程内的数据。Task 存储、Session、Cache、限流、认证记录、Search 与对象存储的进程内实现在集群里每个进程一份，配置了 `fabric.seeds` 的进程没有在 `fabric.allow_process_local` 列出它们时启动失败；每项的判据与后果见 [扩容指南](docs/SCALING.md#进程内数据的判定)：

| 数据 | 跨主机时的要求 |
|---|---|
| Task 存储 | 共享的 PostgreSQL、MySQL、TiDB、Redis 或 Valkey，构建时打开 `task-postgres`、`task-mysql` 或 `task-redis` feature |
| Session、Cache 与限流 | 注册 `RedisPlugin` 并设 `redis.url`，再把 `session.backend`、`cache.backend`、`security.rate_limit.backend` 写成 `redis`（缺省 `memory` 是进程内实现；feature `cluster-backends` 编入 `redis` 与 `task-redis`，并为已选入的 `session`、`cache`、`security` 打开 Redis 后端）；session 也可以存进共享数据库：注册 `SeaOrmPlugin` 并设 `session.backend = "database"`（feature `session` 加 `seaorm-postgres`，它同时打开 PostgreSQL session 存储；MySQL 与 TiDB 换成 `seaorm-mysql`） |
| 认证记录 | 注册连共享 PostgreSQL、MySQL 或 TiDB 的 `SeaOrmPlugin`，用 `AuthPlugin::new().with_database(accounts)`（feature `auth` 加 `seaorm-postgres`，它同时打开 PostgreSQL 认证存储；MySQL 与 TiDB 换成 `seaorm-mysql`），start 时建表；Fly 后台用 `FlyAccountPlugin::seaorm(base, home)` 一并接好账户、认证记录与 session。自管连接时把 `SqlAuthStore` 交给 `with_store`，见 [认证合同](docs/AUTH.md) |
| Search | `search.engine` 选 `database` 或外部引擎，不用 `memory` |
| 对象存储 | `ObjectStorePlugin::new()` 加 `object_store.s3.*`，不用 `ObjectStorePlugin::memory()` 或 `object_store.local.root`（全部进程挂载同一共享目录时除外，并在 `fabric.allow_process_local` 列出 `object_store`） |
| Livecell 上传 | `UploadHandler` 写全集群可读的共享存储，S3 兼容存储可用 feature `livecell-object-store`，部署清单见 [Livecell 多进程](deploy/README.md#livecell-多进程) |
| Resident 与显式内存 Cron | 放置面最多 32 个活进程，超过时这两项拒绝新的激活，其余协议面照常服务，见 [产品规格第 10.2 节](docs/SPEC.md#102-n1) |

Livecell 页面固定在 owner 进程，其他接入实例透明转发。owner 退出后从浏览器允许恢复的字段重挂。Rust 私有内存和进行中的上传不恢复。多实例上传需要共享存储，详见 [Livecell 合同](docs/LIVECELL.md)。

所有投递与退出等待都有容量或时间上限。具体保证见 [产品规格](docs/SPEC.md)，安全前提见 [SECURITY.md](SECURITY.md)。

## 依赖补丁

kxed 依赖的 `chitchat`（Fabric gossip）、`fred`（Redis 客户端）与 `sqlx-core`（SQL 驱动）带有仓库内 [`third_party/`](third_party/README.md) 的补丁。`chitchat` 与 `fred` 的副本改名为 `kxed-chitchat`、`kxed-fred`，作为 path 依赖随 kxed 一起解析；`sqlx-core` 是 sea-orm 的传递依赖，只能经 `[patch.crates-io]` 替换：

| crate | 补丁修复的问题 | 不打补丁时 |
|---|---|---|
| `chitchat` 0.13.0 | 以多字节 UTF-8 字符开头的 gossip key 不再越界 panic | 持有集群 PSK 的成员写入这样的 key，会让接收方的 chitchat task panic |
| `fred` 10.1.0 | 调用方已放弃的命令在断线重连后不再写出；command channel 满时不再泄漏排队计数；cluster 的 `ASK` 重定向发往目标节点；形似 pubsub 帧的数组回复不再被吞掉；`ExclusiveConnection::request_response` 读到 EOF 时返回 IO 错误 `Connection closed before reply.`，不再返回 Null | 已按失败返回的 Task 接纳、取消或检查点可能在 Redis 恢复后迟到落地；低流量连接上的命令一直等到 command timeout；slot 迁移期间写新 key 失败并让整个 cluster client 停止重连；一条回复被吞后同一连接的回复全部错位；握手期间被端口代理或重启节点关闭的连接被 `fail_fast` 直接报成 `Protocol Error: Expected string.`，无密码时的 PING 握手还会在已关闭的连接上静默通过 |
| `sqlx-core` 0.9.0 | 连接回池时池已关闭、超龄与探测判否三种情况直接丢弃连接，探测通过后不再追加 ping；TLS 连接 flush 与 shutdown 不再等服务端回包；连接池硬关闭损坏的连接时不再等写缓冲写出；关池时立即放弃 `min_connections` 维护的建连与退避 | 数据库黑洞时池名额被占住，直到内核放弃 TCP 重传；数据库停机又恢复后，关池要等维护的退避与下一次建连结束，进程停机以 `database close timed out` 失败 |

Cargo 只读取根 workspace 的 `[patch.crates-io]`，依赖 kxed 的应用拿不到 kxed 仓库里的补丁表。启用 `task-postgres`、`task-mysql`、`seaorm-postgres`、`seaorm-mysql`、`auth-postgres` 或 `auth-mysql` 的应用，以及不经 facade、直接依赖 `kxed-task`、`kxed-plugin-seaorm`、`kxed-plugin-auth`、`kxed-plugin-session` 或 `kxed-livecell-fly` 并打开其 PostgreSQL 或 MySQL 驱动 feature 的应用，要在自己的根 `Cargo.toml` 写上这张补丁表；默认组合与 SQLite 不编译 sqlx-core 的网络驱动，不需要它：

```toml
[patch.crates-io]
sqlx-core = { git = "https://github.com/StringKe/kxed.git" }
```

`sqlx-core` 副本导出编译期标记 `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`，PostgreSQL 与 MySQL 驱动下用到它的 kxed crate 在编译期引用：漏抄补丁表时编译直接失败，不会静默拿到上游原版。`cargo xtask docs-check` 核对这里的代码块与本表覆盖根 `Cargo.toml` 的全部补丁，`cargo xtask readme-consumer --patch-guard` 给快速开始的工程加上 `task-postgres`，证明漏抄时编译失败、加上本节补丁表后编译通过。补丁保留到上游发版包含同样修复为止，删除条件见 [`third_party/README.md`](third_party/README.md)。

## 平台支持

| 平台 | 状态 |
|---|---|
| Linux（x86_64、aarch64） | 部署平台。部署模板、多进程门禁与故障注入记录都在 Linux 上运行 |
| macOS | 本机开发、测试与基准平台；网络分区、慢盘等故障注入需要 Linux 内核，在 macOS 主机进程里记 UNKNOWN，改在 OrbStack 等 Linux 容器里运行 |
| Windows | 不支持。产品 crate 有非 Unix 的编译分支，但没有构建与测试证据，从 workspace 根构建会在 benchmark crate 失败 |

## 文档与示例

- [文档索引](docs/README.md)：教程、合同、设计、配置和验证的统一入口。
- [术语表](docs/GLOSSARY.md)：文档里英文术语与中文术语的含义。
- [示例目录](examples/README.md)：最小应用、完整 backend、插件与 Livecell 示例。
- [Fly 教程](docs/FLY-GUIDE.md)：从零编写 CRUD 应用并接上登录、租户与 session。
- [部署指南](deploy/README.md)：Compose、EC2、Kubernetes 与可观测性。
- [扩容指南](docs/SCALING.md)：从单进程到多进程要换掉的数据与要核对的配置。
- [升级指南](docs/UPGRADING.md)：破坏性变化的迁移步骤与定位旧写法的搜索式。
- [已知问题](docs/KNOWN-ISSUES.md)：影响应用的未修复缺陷与缺少验证证据的行为，以及仓库自己的验证缺口。
- [贡献指南](CONTRIBUTING.md)：代码规范、测试和提交要求。
- [变更记录](CHANGELOG.md)：用户可见的行为变化，发布前记在 Unreleased。
- [发布流程](docs/RELEASING.md)：推送前的发布检查；决定发布到 crates.io 时的版本号、crate 发布顺序与发布后核对。

## 验证

完整本地门禁入口：

```bash
cargo xtask gate
```

门禁顺序与失败续跑方式见 [贡献指南](CONTRIBUTING.md#本地门禁)。各场景当前的吞吐、延迟与资源占用见 [当前性能结果](docs/PERFORMANCE.md)，性能阈值见 [性能与容量验收](docs/BENCH.md)，实际运行结果见 [验收记录](docs/verification/README.md)。历史结果只证明记录中的 revision。
