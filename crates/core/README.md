# 契约内核（`kxed-core`）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-core` 是 kxed 的最底层契约内核，定义配置仓库、`Plugin` 生命周期 SPI、应用上下文 `AppCtx`、统一错误 `AppErr`、HTTP 请求流水线与 WebSocket 传输接口。日常开发业务应用时通过 `kxed` 主包与 `kxed::plugin` 直接使用这些类型；编写不依赖主包的独立插件时直接依赖本 crate（完整教程见 [Plugin 指南](docs/PLUGIN.md) 与 [运维命令](../../docs/guide/04-commands.md)）。

## 快速接入

业务应用推荐直接依赖主包 `kxed = "0.0.19-alpha"`（见[仓库 README 快速开始](../../README.md#快速开始)）。编写独立插件 crate 时，在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-core = "0.0.19-alpha"
```

本 crate 直接重导出 `#[derive(ConfigSection)]`、`#[derive(Validate)]` 与 `StatusCode`，插件无需单独引入 `kxed-macros`、`garde` 或 `http`。

## 核心模块与契约

| 核心接口 | 职责 |
| --- | --- |
| `plugin::Plugin`、`PluginManager` | 插件生命周期钩子：`declare`（声明依赖与能力）-> `build` -> `start` / `ready` -> `begin_drain` / `drain` / `shutdown`，以及集群本地后端预检 `ProcessLocalSurface` |
| `AppCtx`、`AppCtxAccess` | 请求与后台任务共用的类型化状态读取（`state`、`require_state`）与配置读取（`config`） |
| `AppErr`、`Reject`、`CallFailure` | 携带机器码（`with_code`）、退避秒数（`with_retry_after`）与附加字段（`with_detail`）的统一错误模型（公开错误枚举均标 `#[non_exhaustive]`，分类规则见 [产品规格](../../docs/SPEC.md)） |
| `Ws`、`WsFrame`、`WsRoutes` | WebSocket 路由注册与对象安全的 `ConnectionSink` 读写契约（`/healthz`、`/readyz`、`/metrics` 为保留路径，路由表在首个 `ready` 前封存） |
| `PageQuery`、`CursorQuery`、`Collection<T>` | 标准页码与游标分页提取器及 JSON 响应封装，见 [`handler/pagination`](src/handler/pagination/README.md) |
| `Crypto`、`Signer`、`Cookies`、`VerifiedWebhook` | 基于 `app.key` 的加解密、签名 URL / Token、Cookie 保护与 Webhook 验签，见 [`crypto`](src/crypto/README.md) |

可选 Feature：

- `sea-orm`：提供 `From<sea_orm::DbErr> for AppErr` 转换。

流式上传提取器 `Multipart` 与 `FileRule`（见 [`handler/multipart`](src/handler/multipart/README.md)）已内置于本 crate，主包 `kxed` 通过 `multipart` feature 按需重导出。

## 托管协程与阻塞池约束

- **异步协程（`PluginRun::spawn` / `PluginTasks::spawn`）**：只接收协作式异步 future，单次 `poll` 必须有界；超出停机预算后由 `PluginManager` 中止并等待结束后再释放下层依赖。
- **同步阻塞池（`PluginTasks::spawn_blocking`）**：运行在进程级有界线程池上，队列或插件配额满时同步返回 `PluginError::Capacity`；一旦开始执行的同步闭包无法被抢占，停机只取消排队中的作业，实现方须自行限制输入规模与单次耗时。

本地生成 API 文档：

```bash
cargo doc --locked -p kxed-core --open
```
