# kxed-core

`kxed-core` 是 kxed 的独立 framework kernel package，提供 Config Repository、Plugin SPI、lifecycle、health、typed App state、HTTP pipeline stage、`RequestContext` 与 `Identity` 合同，以及 `AppCtx`、`AppErr`、`Reject`、`Uid` 和 `Ws` / `WsFrame` / `WsRoutes` 组成的 WebSocket transport 合同。它不要求依赖 `kxed` facade。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，并照抄[仓库 README 快速开始](../../README.md#快速开始)的 `[patch.crates-io]`。

第三方 plugin 直接实现 `kxed_core::plugin::Plugin` 的 7 个方法：`declare` 里经 `PluginDeclaration` 声明 concrete 或 typed capability 依赖与顺序，`build` 拿 `PluginBuild`，`start` 与 `ready` 共用 `PluginRun`，`begin_drain`、`drain` 与 `shutdown` 共用 `PluginStop`，在这三种上下文里使用受生命周期约束的 state、task 与 HTTP transform。完整合同见 [Plugin 指南](../../docs/PLUGIN.md)。

WebSocket 路由从 framework state 里的 `WsRoutes` 注册，handler 签名是 `Fn(Ws) -> Future<Output = Result<(), AppErr>>`。`Ws` 的写入面是 object-safe 的 `ConnectionSink`，由 host runtime 提供实现；`/healthz`、`/readyz`、`/metrics` 被保留，路由表在全部 `start` 之后、第一个 `ready` 之前 seal 一次。

`AppErr` 带可选的机器码（`with_code`）、退避（`with_retry_after`）与附加字段（`with_detail`）：都不设时响应体是纯文本 message，设了 code 或 detail 时是 `{"error": code, "message": ..., <detail>: ...}` 平铺 JSON。`Reject` 实现 `Display` 与 `std::error::Error`，`code()` 与 `is_retryable()` 给出稳定机器码和重试类别。`kxed_core::StatusCode` 再导出 `http::StatusCode`，plugin 不必另加 `http` 依赖。公开错误枚举都是 `#[non_exhaustive]`。

`PluginRun::spawn` 和 `PluginTasks::spawn` 只接收协作式 async future。future 的每次 poll 必须有界，deadline 后 manager 会 abort 并 join，随后才释放 dependency。

`PluginTasks::spawn_blocking` 使用 process-scoped 有界 worker。Rust 不能抢占已经开始的同步闭包，因此 operation 必须自行限制输入、计算量和最长耗时，也不能依赖 Plugin shutdown hook 才能结束。deadline 只取消仍在排队的 operation；已经运行的 operation 会继续占用 process worker，直到自行返回。进程级队列或所属 plugin 的托管任务配额已满时同步返回 `PluginError::Capacity`，调用方据此与 plugin 关闭、未激活区分。

API 文档在本地用 `cargo doc --locked -p kxed-core --open` 生成。
