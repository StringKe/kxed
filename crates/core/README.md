# kxed-core

插件可以只依赖 `kxed-core` 声明生命周期、请求处理和共享状态。应用使用 [kxed](../kxed/README.md) 装配插件。两者通过 `AppState` 共享已注册的对象。

## 快速接入

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git", branch = "main" }
```

按[插件教程](docs/PLUGIN.md)注册路由。`ConfigSection`、`Validate` 和 `StatusCode` 都可直接导入。测试依赖再开 `testing`，用 `kxed_core::testing::PluginHarness` 检验启动、失败回滚和停机。

## 核心模块与契约

| 任务 | 接口 |
| --- | --- |
| 注册和管理插件 | `Plugin`、`PluginManager`、`ProcessLocalSurface` |
| 选择进程角色，协调后台批次与预排空 | `ProcessRole`、`ProcessCapabilities`、`PluginRun::spawn_batch_worker`、`BackgroundDrain`、`HeartbeatLoop`，见[后台工作](docs/PLUGIN.md#9-managed-task) |
| 在请求和后台任务中读状态 | `AppCtx` 的 `state`、`require_state`、`config` |
| 登记独立 HTTP 路由和地址约束 | `HttpListenerService`、`HttpListenerBindPolicy`、`ExtraHttpListeners`，见[独立监听](../../docs/reference/HTTP.md#独立-http-监听) |
| 记录调用身份、租户及审计信息 | `RequestContext`、`CurrentTenant`、`audit::Actor`，见[身份传播规则](../../docs/reference/AUDIT.md) |
| 对一批资源授权或过滤内存列表 | `auth::AuthHandle`、`auth::BatchAuthzRequest`、`auth::FilterPlan`，见[记录授权](../../docs/reference/PROCEDURE.md#3-输入校验与记录授权) |
| 声明调试面板、按请求记录脱敏事件 | `debug_trace::TraceContributor`、`TraceRegistry`、`record_with`，见[插件记录](docs/PLUGIN.md#为调试请求提供记录) |
| 返回[业务错误](../../docs/reference/SPEC.md)或[上报异常](../../docs/reference/ERROR-REPORTING.md) | `AppErr`、`Reject`、`CallFailure`。可选 `sea-orm` 提供数据库错误转换 |
| 挂载 WebSocket | `Ws`、`WsFrame`、`WsRoutes`、`ConnectionSink` |
| [列表分页](../../docs/reference/PAGINATION.md) | `PageQuery`、`CursorQuery`、`Collection<T>` |
| [流式上传](../../docs/reference/UPLOADS.md) | `Multipart`、`FileRule`。主包需开启 `multipart` |
| [加密与验签](../../docs/reference/CRYPTO.md) | `Crypto`、`Signer`、`Cookies`、`VerifiedWebhook` |

## 托管协程与阻塞池约束

- 插件内常驻任务用 `PluginRun::spawn`。只在后台角色工作的循环用 `spawn_worker`，需要暂停和恢复的批处理优先选 `spawn_batch_worker`。动态异步作业用 `PluginTasks::spawn`。每次 `poll` 都要及时返回。
- `PluginTasks::spawn_blocking` 用于同步工作。队列或配额已满返回 `PluginError::Capacity`。停机只能取消排队作业，已经开始的闭包需自行限制耗时。

用 `cargo doc --locked -p kxed-core --open` 查本地 API。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
