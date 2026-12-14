# kxed-core

编写插件或自定义宿主时，直接依赖 `kxed-core`。开发业务应用可从[主包](../../README.md)导入同一组接口。

## 快速接入

```toml
[dependencies]
kxed-core = "0.0.19-alpha"
```

按[插件教程](docs/PLUGIN.md)注册路由并用 `PluginHarness` 测试。`ConfigSection`、`Validate` 和 `StatusCode` 都可直接导入。

## 核心模块与契约

| 任务 | 接口 |
| --- | --- |
| 注册和管理插件 | `Plugin`、`PluginManager`、`ProcessLocalSurface` |
| 在请求和后台任务中读状态 | `AppCtx` 的 `state`、`require_state`、`config` |
| 返回[业务错误](../../docs/reference/SPEC.md)或[上报异常](src/report/README.md) | `AppErr`、`Reject`、`CallFailure`。可选 `sea-orm` 提供数据库错误转换 |
| 挂载 WebSocket | `Ws`、`WsFrame`、`WsRoutes`、`ConnectionSink` |
| [列表分页](src/handler/pagination/README.md) | `PageQuery`、`CursorQuery`、`Collection<T>` |
| [流式上传](src/handler/multipart/README.md) | `Multipart`、`FileRule`。主包需开启 `multipart` |
| [加密与验签](src/crypto/README.md) | `Crypto`、`Signer`、`Cookies`、`VerifiedWebhook` |

## 托管协程与阻塞池约束

- `PluginRun::spawn` 和 `PluginTasks::spawn` 运行异步任务。每次 `poll` 必须及时返回，停机超时后管理器中止任务并等待结束。
- `PluginTasks::spawn_blocking` 用于同步工作。队列或配额已满返回 `PluginError::Capacity`。停机只能取消排队作业，已经开始的闭包需自行限制耗时。

用 `cargo doc --locked -p kxed-core --open` 查本地 API。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
