# kxed

用 `App` 在同一进程运行 HTTP、WebSocket、TCP、UDP 和后台任务。处理函数从 `AppCtx` 读取请求身份、配置和共享对象，失败时返回 `AppErr`。

[第一个接口](#快速接入) · [公开 API](#公开-api-导览) · [按需开启特性](#协议与可观测可选-feature) · [日志与指标](#日志与离线指标) · [验证应用](../../docs/reference/TESTING.md)

## 快速接入

将依赖写入 `Cargo.toml`。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main" }
```

在新项目中，用以下代码替换 Cargo 生成的主程序。

```rust,no_run
use kxed::prelude::*;

#[query(public, get = "/hello")]
async fn hello(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("hello from kxed".to_owned())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

执行 `cargo run`。另开终端发起 GET，响应体应为 JSON 字符串 `"hello from kxed"`。`public` 允许匿名访问。验证后按 Ctrl+C 停止服务。

```bash
curl -fsS -w '\n' http://127.0.0.1:8080/hello
```

## 启动、配置与扩展要点

1. 从工程目录执行 `cargo run -- config check` 和 `cargo run -- routes`，核对[配置](../../docs/reference/CONFIGURATION.md#配置预检)和对外路由。单独的 HTTP 监听启动后再按名称检查实际地址。
2. 纯内存依赖用 `App::provide`，按配置创建依赖用 `provide_with`。连接池和后台循环由[插件](../core/docs/PLUGIN.md)管理。插件启用通常分两步，在 Cargo 选特性，再在 `App` 上注册实例。
3. 一直运行到停机信号用 `run()`。测试或嵌入其他进程时用 `start()`，保存返回的 `Running` 并在退出前调用 `shutdown().await`。
4. 多实例部署前检查[共享存储和集群配置](../../docs/how-to/SCALING.md)。`web` 角色提供业务端口，`worker` 角色处理后台任务。两者共用配置时核对[独立 HTTP 监听](../../docs/reference/HTTP.md#独立-http-监听)是否在预期角色启用。

### 离线预检与运行状态

嵌入其他进程时，先用 `App::check_config()` 读取 `ConfigReport`。`is_ok()` 只判断 `errors` 是否为空，`hints`、`unclaimed` 和 `cluster_consistent` 可帮助核对提示、未认领配置及节点间差异。预检不启动插件，运行时注册的路由、依赖连接和实际端口仍须在启动后验证。

运行中可通过 `Running` 读取下列信息。

| 目标 | 方法 | 使用场景 |
| --- | --- | --- |
| 核对实际监听 | `http_addr()`、`ws_addr()`、`management_addr()` | 使用动态端口时以启动后的地址为准。未单设 WebSocket 或运维端口时，相应地址可为空 |
| 查询具名服务 | `http_listener_addr(name)`、`tcp_addr(name)`、`udp_addr(name)` | 名字不存在或角色未启用该监听时返回 `None` |
| 调用应用能力 | `app()` | 返回不带请求身份的 `AppCtx`，可查共享状态、提交任务 |
| 观察插件和进程 | `lifecycle_phase()`、`plugin_statuses()`、`terminal_failure().await` | 最后一项等待插件或 Fabric 的终局失败，并返回来源和原因。宿主应结束该进程并重启 |

外部依赖短时不可用时，用 `App::health_check(name, check)` 登记就绪检查。单项需要不同频率时用 `health_check_every(name, every, check)`。`every` 是本次结束到下次开始的间隔，范围 100 毫秒到 1 小时。名称须唯一，由 1 到 64 个可见 ASCII 字符组成，探针会显示名称，避免放入连接信息。

检查返回错误、超时或 panic 都计一次失败。连续失败达到 `health_checks.failure_threshold` 后 `/readyz` 返回 503，下一次成功就清除该项失败。见[就绪与恢复测试](tests/integration/health_check.rs)。

## 公开 API 导览

| 主题 | 公开入口 |
| --- | --- |
| 应用与启动 | [`App`]、[`app::Running`]、[`app::PluginSet`]、[`app::AppCtxAccess`]（任意上下文读取 `state`、`require_state`、`config`）、[`config::ConfigReport`] |
| Procedure 契约 | `#[query]`、`#[mutation]`、`#[subscription]`，[`procedure::Procedure`]、[`procedure::AppCtxProcedures`]、[`procedure::AppCtxPublish`]、[`procedure::Streamed`]、[`procedure::Id`]、[`procedure::WithId`]、[`procedure::ListInput`] |
| 原生 HTTP | [`AppCtx`]、[`AppErr`]、[`http::Router`]、[`http::extract::Valid`]、[`http::HttpListenerService`]。查[路由、站点和端口](../../docs/reference/HTTP.md)，SSE 见 `kxed::http::sse` |
| WebSocket、TCP 与 UDP | [`net::Ws`]、[`net::WsFrame`]、[`net::Socket`]、[`net::TcpService`]、[`net::UdpService`]。主动连接用 [`net::TcpClient`]、[`net::TcpClientSession`]、[`net::UdpRpcClient`]，详见[收发与重连](../../docs/reference/TCP-UDP.md) |
| Task 与 Cron | [`task::TaskService`]、[`task::Submit`]、[`task::TaskHandle`]、[`task::TaskOutputError`]、[`task::CronSchedule`]，存储位于 `kxed::task::storage` |
| Event | [`event::AppCtxEvent`]（`ctx.emit(event).await`）、[`event::Emit`]、[`event::EmitError`] |
| Resident | [`resident::ResidentRef`]、[`resident::ResidentCallError`] |
| 跨进程调用与失败分类 | `#[dispatch]` 与 [`dispatch::DispatchError`]；[`error::FailureClass`] 与 `#[derive(CallFailure)]` |
| 在线推送与房间 | [`presence::AppCtxPush`]、[`presence::AppCtxPresence`]、[`presence::TopicMembers`]、[`presence::BroadcastError`]、[`presence::TopicSubscription`] |
| 运维命令 | `command::Command`（trait 与 derive）、[`command::Output`]、[`command::Record`]、[`command::Table`]、[`command::usage_error`]、`command_group!` |
| 配置、密钥与身份 | [`config::ConfigLoader`]、`config::ConfigSection`（trait 与 derive）、[`config::Secret`]、[`identity::Identity`] |
| 插件与集成测试 | `kxed::plugin`、`kxed::plugins`；集成测试客户端 `kxed::testing`（需开启 `testing` feature） |
| 日志与资源上限 | `kxed::logging`、`kxed::limits` |
| 标识、金额与工具 | `kxed::id`、`kxed::money` 和 `kxed::url` 默认可用。见 [ID 编码、时间和字节处理](../utils/README.md) |

低频游标、ID 解析错误与 `MAX_*` 常量见对应模块文档与 [产品规格](../../docs/reference/SPEC.md)。

## 协议与可观测可选 Feature

| Feature | 作用 |
| --- | --- |
| `tls`、`tls-ring` | 启用进程内 TLS 终止（`server.tls.*`），支持证书热加载；`tls` 使用 aws-lc-rs，`tls-ring` 使用 ring（同开时取 aws-lc-rs） |
| `tls-acme`、`tls-acme-route53` | 使用 ACME 自动申请和续订证书。后者提供 Route 53 的 DNS 验证 |
| `http2` | 启用 HTTP/2（`server.http.h2.*`）；TLS 下经 ALPN 协商，明文需显式设 `h2c = true` |
| `grpc` | 隐含 `http2`，提供 `kxed::grpc::ctx(&request)` 提取 `AppCtx` 及保留重试分类的 `kxed::grpc::status` 错误转换 |
| `compression` | 启用业务路由响应压缩（gzip、br、zstd，配置段 `server.http.compression.*`） |
| `static-files` | 启用静态文件目录挂载（配置段 `static_files.mounts[]`） |
| `multipart` | 导出流式上传提取器 `kxed::http::extract::Multipart`（与 `object-store` 同开时 `FilePart` 额外提供 `store`，见 [表单上传](../../docs/reference/UPLOADS.md) 与 [object-store README](../plugins/docs/OBJECT-STORE.md)） |
| `procedure-client` | 在 `kxed::procedure` 下导出 Rust 远程路由类型 `Placement` 与 `RpcRouter` |
| `otel` | 经 OTLP/HTTP 导出链路追踪、HTTP 指标与日志（`telemetry.*`）；独立程序调用 `kxed::logging::init()` 时须保留返回的 `LogGuard` 直至退出 |
| `testing` | 导出免开公网端口的测试工具 `kxed::testing::{PluginHarness, TestApp, TestTcp, TestUdp, TestWs, CapturedLogs}` 与 `kxed::testing::reqwest` |
| `debug-bar` | 由调试插件收集请求及各插件的记录。接入前检查授权和脱敏设置 |

任务持久化按后端选择 `task-sqlite`、`task-postgres`、`task-mysql`、`task-redis` 或 `task-redis-tls`。数据库访问、登录和应用层缓存各自使用独立特性，见[插件清单](../plugins/docs/README.md)。

## 日志与离线指标

服务默认从 `RUST_LOG` 和 `KXED_LOG_FORMAT` 读取日志级别与格式，缺省为 `info` 和 `text`。命令进程默认 `warn`，日志写 stderr，stdout 留给命令结果。`-v`、`-vv` 可分别切换到 `info`、`debug`。已有日志订阅者时可用 `without_logging()` 交给宿主管理。

| 要做什么 | 入口与边界 |
| --- | --- |
| 上报请求错误 | `App::report_errors`、`dont_report`、`report_sample`，见[上报与丢弃计数](../../docs/reference/ERROR-REPORTING.md) |
| 在后台解析 panic 堆栈 | 显式调用 [`logging::install_tracing_panic_hook`]，或用 [`logging::install_panic_hook`] 接收 `PanicReport`。默认继续调用原有钩子。进程级钩子装一次即可 |
| 确认异常已经处理 | 保存 `PanicHookGuard`。`wait_flush(timeout)` 返回是否按期处理完此前入队的报告，`dropped_total()` 返回丢弃数。默认队列 64 条，堆栈最多 8192 字节，主线程 panic 等待最多 2 秒。丢弃句柄不会恢复原钩子 |
| 让短命进程导出指标 | [`logging::PrometheusTextfile`] 把样本写入目录中的 `.prom` 文件，由 `node_exporter` 的 textfile collector 读取。与服务进程的 `/metrics` 分开配置 |

为同一文件安排一个写入者。`write` 和 `write_raw` 在阻塞线程写同目录临时文件，再重命名覆盖目标。同步程序用 `write_sync` 或 `write_raw_sync`。Unix 权限默认 `0644`，可用 `with_unix_mode` 调整。写入失败时，核对采集器实际读取的文件及其更新时间。

```rust,no_run
use kxed::logging::{PrometheusMetric, PrometheusMetricKind, PrometheusSample, PrometheusTextfile};

static PENDING: PrometheusMetric = PrometheusMetric {
    name: "jobs_pending",
    help: "等待处理的任务数",
    kind: PrometheusMetricKind::Gauge,
};

fn main() -> std::io::Result<()> {
    let sample = PrometheusSample::new(&PENDING, 3.0).label("queue", "reports");
    PrometheusTextfile::new("metrics", "jobs.prom").write_sync(&[sample])
}
```

[上手教程](../../docs/guide/README.md) · [官方插件](../plugins/docs/README.md) · [主包服务端渲染示例](examples/README.md) · [独立应用示例](../../examples/README.md)

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
