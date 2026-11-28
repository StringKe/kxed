# kxed 应用主包（Facade）

> [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架主包：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [crates.io](https://crates.io/crates/kxed)

`kxed` 是全栈 Rust 后端框架的官方主包。应用只需通过 crates.io 引入单一依赖 `kxed = "0.0.1-alpha"` 与 `use kxed::prelude::*;`，即可在同一套代码中声明双模 Procedure 接口、原生协议路由、持久后台任务、领域事件、有状态常驻实体与服务端驱动界面。

> [!IMPORTANT]
> 当前版本属于 Alpha 预发布阶段（`0.0.1-alpha`；版本号第 1 位为大版本、第 2 位为小版本、第 3 位为日常发布递增序号及 `-alpha` / `-beta` 阶段标识），公开 API 与内部集群协议在 Alpha 迭代间可能调整，尚未进入正式稳定 Release。在线文档与交互示例见 [https://kxed.dev/docs](https://kxed.dev/docs)。

## 快速接入

在应用的 `Cargo.toml` 中添加 `kxed`（或运行 `cargo add kxed@0.0.1-alpha`）：

```toml
[dependencies]
kxed = "0.0.1-alpha"
```

单进程（`N=1`）零外部依赖即可直接启动；横向扩容（`N>1`）只需启动更多相同二进制进程并开启 `fabric.discovery.mode` 自动发现（或配置 `fabric.seeds`），业务函数签名一行不改。底层节点 ID 与内部网格通信均封装在框架内部，不暴露到业务代码中。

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

## 核心能力速览

| 能力模块 | 核心用途 | 主参考文档 |
| --- | --- | --- |
| Procedure 契约 | 用 `#[query]`、`#[mutation]`、`#[subscription]` 声明业务函数，统一经过 8 步安全流水线，同时暴露标准 REST 路由、`/_rpc`、`/_rpc/ws` 与多端客户端 | [Procedure 参考](../../docs/PROCEDURE.md) |
| 原生协议层 | 提供 `App::routes`、`App::ws`、`Socket::relay`、`App::tcp`、`App::udp` 与 `GrpcRoutes`，处理 Webhook 原始字节验签、流式上传与自定义二进制协议 | [HTTP 参考](../../docs/HTTP.md)、[WebSocket 参考](../../docs/WEBSOCKET.md) |
| Task / Cron / Event | 持久异步队列、周期调度、Map / MapReduce、退避重试、死信队列，以及本机、全进程与 `durable` 三种领域事件投递 | [Task 合同](../../capabilities/task/docs/TASK.md)、[Event 合同](../../capabilities/event/docs/EVENT.md) |
| 有状态 Resident | 按业务 ID 在集群内单实例串行读写内存状态，内置 HRW 放置、quorum 接管门控、空闲回收与外部存储 `fence` | [Resident 合同](../../capabilities/resident/docs/RESIDENT.md) |
| 官方插件与 Livecell / Fly | 关系数据库、缓存、认证授权、全文检索、对象存储、OpenAPI / MCP / gRPC，以及纯服务端 Rust 驱动的实时界面与管理后台 | [官方插件总表](../../plugins/README.md)、[Fly 应用层](../../plugins/livecell/fly/docs/FLY.md) |

## 启动、配置与扩展要点

- **零配置回环启动**：未设置环境变量时，HTTP、业务 TCP / UDP 与 Fabric 端口默认绑定本机回环地址；统一使用 `#[kxed::main]` 作为入口，停机后运行时最多再等待 2 秒阻塞任务。
- **日志与 CLI 预检**：`run()` 自动按 `RUST_LOG` 与 `KXED_LOG_FORMAT` 初始化日志（可用 `App::logging(..)` 自定义或 `App::without_logging()` 跳过）；运行 `./app config check` 可在不启动监听的前提下校验配置与路由冲突（见 [配置预检](../../docs/CONFIGURATION.md#配置预检) 与 [运维命令](../../docs/guide/09-commands.md)）。
- **状态注入与插件生命周期**：普通共享对象用 `App::provide(value)` 或 `App::provide_with(|config| ..)` 注册；需管理连接池或后台常驻协程时实现 `kxed::plugin::Plugin`（见 [Plugin 指南](../core/docs/PLUGIN.md)）。多进程上线清单见 [部署指南](../../deploy/README.md)。
- **常用生态重导出**：主包直接重导出 `kxed::tracing`、`kxed::serde_json`、`kxed::tokio`、`kxed::axum`、`kxed::garde` 与 `kxed::utoipa`，应用无需重复维护同版本基础依赖。

## 公开 API 导览

高频接口通过 `kxed::prelude::*` 一次引入；根路径导出 [`App`]、[`AppCtx`]、[`AppErr`]、[`Result`]、`CallFailure`、核心属性宏以及 `command_group!`、`username_or_id_command!`。其余类型按主题模块组织（属性宏如 `#[task]` 与模块 `kxed::task` 分属不同命名空间，互不冲突）：

| 主题 | 公开入口 |
| --- | --- |
| 应用与启动 | [`App`]、[`app::Running`]、[`app::PluginSet`]、[`app::AppCtxAccess`]（任意上下文读取 `state`、`require_state`、`config`）、[`config::ConfigReport`] |
| Procedure 契约 | `#[query]`、`#[mutation]`、`#[subscription]`，[`procedure::Procedure`]、[`procedure::AppCtxProcedures`]、[`procedure::AppCtxPublish`]、[`procedure::Streamed`]、[`procedure::Id`]、[`procedure::WithId`]、[`procedure::ListInput`] |
| 原生 HTTP | [`AppCtx`]、[`AppErr`]、[`http::Router`]，提取器（含 [`http::extract::Valid`]）位于 `kxed::http::extract`，SSE 位于 `kxed::http::sse` |
| WebSocket、TCP 与 UDP | [`net::Ws`]、[`net::WsFrame`]、[`net::Socket`]、[`net::TcpService`]、[`net::UdpService`]，分帧编解码器位于 `kxed::net::codec` |
| Task 与 Cron | [`task::TaskService`]、[`task::Submit`]、[`task::TaskHandle`]、[`task::TaskOutputError`]、[`task::CronSchedule`]，存储位于 `kxed::task::storage` |
| Event | [`event::AppCtxEvent`]（`ctx.emit(event).await`）、[`event::Emit`]、[`event::EmitError`] |
| Resident | [`resident::ResidentRef`]、[`resident::ResidentCallError`] |
| 跨进程调用与失败分类 | `#[dispatch]` 与 [`dispatch::DispatchError`]；[`error::FailureClass`] 与 `#[derive(CallFailure)]` |
| 在线推送与房间 | [`presence::AppCtxPush`]、[`presence::AppCtxPresence`]、[`presence::TopicMembers`]、[`presence::BroadcastError`]、[`presence::TopicSubscription`] |
| 运维命令 | `command::Command`（trait 与 derive）、[`command::Output`]、[`command::Record`]、[`command::Table`]、[`command::usage_error`]、`command_group!` |
| 配置、密钥与身份 | [`config::ConfigLoader`]、`config::ConfigSection`（trait 与 derive）、[`config::Secret`]、[`identity::Identity`] |
| 插件与集成测试 | `kxed::plugin`、`kxed::plugins`；集成测试客户端 `kxed::testing`（需开启 `testing` feature） |
| 日志与资源上限 | `kxed::logging`、`kxed::limits` |

低频游标、ID 解析错误与 `MAX_*` 常量见对应模块文档与 [产品规格](../../docs/SPEC.md)。

## 协议与可观测可选 Feature

以下 feature 默认关闭；若配置文件启用了对应开关但编译时未开启该 feature，进程会在启动期报错拒绝（完整配置键见 [配置参考](../../docs/CONFIGURATION.md)）：

| Feature | 作用 |
| --- | --- |
| `tls`、`tls-ring` | 启用进程内 TLS 终止（`server.tls.*`），支持证书热加载；`tls` 使用 aws-lc-rs，`tls-ring` 使用 ring（同开时取 aws-lc-rs） |
| `http2` | 启用 HTTP/2（`server.http.h2.*`）；TLS 下经 ALPN 协商，明文需显式设 `h2c = true` |
| `grpc` | 隐含 `http2`，提供 `kxed::grpc::ctx(&request)` 提取 `AppCtx` 及保留重试分类的 `kxed::grpc::status` 错误转换 |
| `compression` | 启用业务路由响应压缩（gzip、br、zstd，配置段 `server.http.compression.*`） |
| `static-files` | 启用静态文件目录挂载（配置段 `static_files.mounts[]`） |
| `multipart` | 导出流式上传提取器 `kxed::http::extract::Multipart`（与 `object-store` 同开时 `FilePart` 额外提供 `store`，见 [Multipart 上传](../core/src/handler/multipart/README.md) 与 [object-store README](../../plugins/object-store/README.md)） |
| `procedure-client` | 在 `kxed::procedure` 下导出 Rust 远程路由类型 `Placement` 与 `RpcRouter` |
| `otel` | 经 OTLP/HTTP 导出链路追踪、HTTP 指标与日志（`telemetry.*`）；独立程序调用 `kxed::logging::init()` 时须保留返回的 `LogGuard` 直至退出 |
| `testing` | 导出免开公网端口的测试工具 `kxed::testing::{PluginHarness, TestApp, TestTcp, TestUdp, TestWs}` 与 `kxed::testing::reqwest` |

补充约定：

- **原生 SSE 流**：`kxed::http::sse::Sse::new(&ctx, stream)` 默认带 15s 保活心跳，进入停机 `drain` 时先发 `event: kxed.drain` 再结束；转发房间广播可用 `ctx.subscribe_topic(topic)?.into_events::<T>()`。
- **领域事件发布**：`ctx.emit(event).await?` 支持链式指定幂等键 `.key(k)` 与 SQL 事务同提交 `.within(&txn)`；`durable` 订阅者首参为 `&TaskCtx` 时可经 `ctx.delivery_key()` 读取去重键。
