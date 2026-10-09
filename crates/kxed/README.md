# kxed

`kxed` 是 one-binary Rust backend framework 的官方默认组合与便利 facade。应用可以用它在同一份代码中编写 HTTP、WebSocket、业务 TCP、业务 UDP、Task、Cron、result dispatch、Event 和 Resident，也可以直接组合独立 capability 和 plugin crates。

`N=1` 是普通 backend 进程。增加相同进程只增加执行面，不改变 handler 或业务 API。成员、mesh、`NodeId`、steal、`tell` 和 `ask` 都不进入 `kxed::prelude`。

```rust,no_run
use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello from kxed\n" }));
        })
        .run()
        .await
}
```

零环境变量时，HTTP、Fabric TCP 和 gossip UDP 都绑定 loopback，用 `App::tcp(name, ..)`、`App::udp(name, ..)` 注册了具名业务监听的应用再绑定 loopback 上的业务 TCP、UDP 端口，可直接作为 N=1 backend 启动。`run()` 在启动前按 `RUST_LOG` 与 `KXED_LOG_FORMAT` 安装进程日志，`App::logging(..)` 换设置，`App::without_logging()` 不安装；`KXED_CONFIG_CHECK=1` 只校验配置不启动，通过退出 0，失败退出 78。多进程部署只设置私网 bind、advertise、seed，并通过 `server.public.enabled`、`tasks.execution.enabled` 和 `tasks.scheduling.enabled` 派生进程能力，应用代码不分叉。

框架提供有界 queue、明确的 `Reject`、Prometheus metrics、SIGINT/SIGTERM graceful shutdown，以及 NGINX、Caddy、EC2、Kubernetes Gateway API 和 Ingress 部署资产。完整规格、示例、性能门禁和部署清单随源码仓库交付。

`App::new()` 绑定 facade 私有默认 assembly。Presence、Event、Resident、唯一的 Task capability、runtime view、Mailbox 和 Transport 始终进入同一个 `PluginManager`；typed config 只改变 execution、scheduling 和公开连接 capability，不关闭当前 binary 的 declaration validation。只需共享一个业务对象时用 `App::provide(value)`，handler 与 plugin 按类型读取；需要管理数据库连接池、缓存或常驻 service 的生命周期时，可以使用 `kxed::plugin` 中的 custom `Plugin`、per-App typed state 和 managed task，也可以直接依赖 `kxed-core`、capability crate 与独立 plugin package 建立组合。依赖按拓扑顺序 build、start、ready，退出时按逆拓扑 drain、shutdown；async service/work task 必须 abort 并 join，显式 blocking operation 服从公开的不可抢占边界。

facade 再导出 `kxed::tracing`、`kxed::serde_json`、`kxed::tokio` 与 `kxed::axum`，应用只依赖 `kxed` 就能写日志、JSON 与 handler。

## 按主题找入口

根路径平铺了全部再导出的名字。Task、Event、Resident 的类型同时按能力分在 `kxed::task`、`kxed::event`、`kxed::resident` 三个模块里，`kxed::TaskService` 与 `kxed::task::TaskService` 是同一个类型。handler 里常用的名字由 `kxed::prelude` 一次引入。

| 主题 | 入口 |
|---|---|
| 应用与启动 | [`App`]、[`Running`]、[`PluginSet`]、[`RuntimeConfig`]，`KXED_CONFIG_CHECK` 预检的 [`ConfigReport`] |
| handler 与 HTTP 错误 | [`AppCtx`]、[`AppErr`]、[`Router`]，extractor 在 `kxed::extract`，SSE 在 `kxed::sse` |
| WebSocket、业务 TCP 与 UDP | [`Ws`]、[`WsFrame`]、[`TcpService`]、[`UdpService`]，分帧编解码器在 `kxed::codec` |
| Task 与 Cron | `kxed::task` 模块：[`TaskService`]、[`TaskHandle`]、[`TaskOptions`]、[`CronSchedule`]，存储实现在 `kxed::task::storage` |
| Event | `kxed::event` 模块：[`EventService`]、[`AppCtxDurableEvents`] |
| Resident | `kxed::resident` 模块：[`ResidentRef`]、[`ResidentId`]、[`ResidentCallError`] |
| 跨进程调用 | `#[dispatch]` 与 [`DispatchError`]，业务错误枚举用 `#[derive(CallFailure)]` 声明 code 与分类 |
| 推送与 topic | [`AppCtxPush`]、[`AppCtxPresence`]、[`TopicMembers`]、[`BroadcastError`] |
| 配置、密钥与身份 | [`ConfigLoader`]、[`ConfigSection`]、[`Secret`]、[`Identity`] |
| Plugin、官方插件与测试 | `kxed::plugin`、`kxed::plugins`；测试工具 `kxed::testing` 要打开 facade 的 `testing` feature |
| 日志与资源上限 | `kxed::logging`、`kxed::limits` |

Cron 分页游标、`Parse*IdError` 与 `MAX_*` 常量这类低频名字在对应模块的文档里查。

## HTTP 层可选 feature

下列 feature 默认关闭，配置键与取值范围见 [配置参考](https://github.com/StringKe/kxed/blob/main/docs/CONFIGURATION.md)。没有编入 feature 却在配置里打开时启动失败。

| feature | 用途 |
|---|---|
| `tls`、`tls-ring` | 进程内 TLS 终止，`server.tls.*`；`tls` 用 aws-lc-rs，`tls-ring` 用 ring，两者同开时固定 aws-lc-rs；证书按内容轮询热加载 |
| `http2` | 公网 HTTP 端口的 HTTP/2，`server.http.h2.*`；TLS 下按 ALPN 协商，明文需 `h2c = true` |
| `grpc` | 隐含 `http2`，加上 `kxed::grpc::status`：tonic service 里把 `AppErr` 与能力错误转成保留重发语义的 `tonic::Status` |
| `compression` | 业务路由的响应压缩（gzip、br、zstd），`server.http.compression.*` |
| `static-files` | 静态目录挂载，`static_files.mounts[]` |
| `multipart` | `kxed::extract::Multipart` 与 `MultipartError` |
| `validate` | `kxed::extract::Valid<Json<T>>` 等声明式校验与 `kxed::garde`；失败响应在 `violations` 里带规则 code，选入 `I18nPlugin` 时字段文案按 locale 渲染；`#[derive(garde::Validate)]` 需要应用直接依赖同版本 `garde` |
| `otel` | 经 OTLP/HTTP 导出 traces、两项 HTTP 指标与可选 logs，`telemetry.*`；Event、Resident、Task 跨进程沿用同一个 trace |
| `testing` | `kxed::testing::{PluginHarness, TestApp, TestWs}` 与 `kxed::testing::reqwest` |

`kxed::sse::Sse::new(&ctx, stream)` 返回 SSE 响应，默认 15s keep-alive；停机进入 drain 时先发带 `retry` 的 `event: kxed.drain` 再正常结束。`Sse::from_topic(&ctx, topic)` 把 topic 广播转成事件流，客户端读得慢时丢帧并计 `kxed_http_sse_dropped_total`。

`AppCtxDurableEvents`（prelude 已引入）的 `emit_durable(event)` 为每个 `#[on(E, durable)]` 订阅者接纳一条持久 Task，`emit_durable_in(&txn, event)` 在 SQL Task 存储的调用方事务里接纳；`emit_durable_with_key` 与 `emit_durable_in_with_key` 带调用方给的稳定 key，同一 key 同一内容重发不重复投递；订阅者经 `durable_delivery_key()` 取本次投递的稳定键。普通 `emit` 不执行 durable 订阅者。

multipart 的 handler 参数写 `kxed::extract::Multipart`。请求体总量受 `server.http.max_body_bytes`（与 `security.body_limit_bytes` 取较小值）约束，超限返回 413 并关闭连接；上传节奏受 `server.http.body_idle_timeout` 与 `body_timeout` 约束，等待请求体期间 `handler_timeout` 暂停计时。单个字段的大小与字段数由 handler 在读取循环里自己累计。

`otel` 构建下 `run()` 默认安装的日志自己执行一次 `ConfigLoader::new().load()` 读取 `telemetry` 段，配置错误让启动失败。用自定义 `ConfigLoader` 的应用先 load，再写 `.logging(Logging::new().telemetry(config.repository())?)`，日志与 App 读同一份配置。不经 `run()` 的程序调用 `kxed::logging::init()` 安装同一份默认设置，返回的 `LogGuard` 要活到 `main` 结束，析构时刷出 trace 与指标。
