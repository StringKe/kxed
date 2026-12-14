# kxed

Rust 后端框架的应用入口。`App` 组装路由、任务和插件，`AppCtx` 提供调用上下文，`AppErr` 表示请求失败。

## 快速接入

将依赖写入 `Cargo.toml`。

```toml
[dependencies]
kxed = "0.0.19-alpha"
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

执行 `cargo run`。另开终端访问 `http://127.0.0.1:8080/hello`，确认收到 `hello from kxed`。

## 启动、配置与扩展要点

- 运行 `./app config check` 检查[配置](../../docs/reference/CONFIGURATION.md#配置预检)，`./app routes` 列出路径。
- 用 `App::provide` 注册共享对象。需要管理连接池和停机顺序时，使用[插件](../core/docs/PLUGIN.md)。
- 多实例部署前检查[共享存储和集群配置](../../docs/how-to/SCALING.md)。

## 公开 API 导览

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

低频游标、ID 解析错误与 `MAX_*` 常量见对应模块文档与 [产品规格](../../docs/reference/SPEC.md)。

## 协议与可观测可选 Feature

| Feature | 作用 |
| --- | --- |
| `tls`、`tls-ring` | 启用进程内 TLS 终止（`server.tls.*`），支持证书热加载；`tls` 使用 aws-lc-rs，`tls-ring` 使用 ring（同开时取 aws-lc-rs） |
| `http2` | 启用 HTTP/2（`server.http.h2.*`）；TLS 下经 ALPN 协商，明文需显式设 `h2c = true` |
| `grpc` | 隐含 `http2`，提供 `kxed::grpc::ctx(&request)` 提取 `AppCtx` 及保留重试分类的 `kxed::grpc::status` 错误转换 |
| `compression` | 启用业务路由响应压缩（gzip、br、zstd，配置段 `server.http.compression.*`） |
| `static-files` | 启用静态文件目录挂载（配置段 `static_files.mounts[]`） |
| `multipart` | 导出流式上传提取器 `kxed::http::extract::Multipart`（与 `object-store` 同开时 `FilePart` 额外提供 `store`，见 [Multipart 上传](../core/src/handler/multipart/README.md) 与 [object-store README](../plugins/docs/OBJECT-STORE.md)） |
| `procedure-client` | 在 `kxed::procedure` 下导出 Rust 远程路由类型 `Placement` 与 `RpcRouter` |
| `otel` | 经 OTLP/HTTP 导出链路追踪、HTTP 指标与日志（`telemetry.*`）；独立程序调用 `kxed::logging::init()` 时须保留返回的 `LogGuard` 直至退出 |
| `testing` | 导出免开公网端口的测试工具 `kxed::testing::{PluginHarness, TestApp, TestTcp, TestUdp, TestWs}` 与 `kxed::testing::reqwest` |

[上手教程](../../docs/guide/README.md) · [官方插件](../plugins/docs/README.md) · [示例](../../examples/README.md)

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
