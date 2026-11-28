# 错误上报

框架提供统一的异步脱敏错误上报管道：在 `App` 上调用 `App::report_errors` 注册回调后，HTTP 5xx、未捕获 panic、后台任务失败与领域事件订阅报错都会自动汇总为 `ErrorEvent` 投递；业务代码对已降级处理的异常可调用 `ctx.report(&error)` 主动上报。

## 快速上手

在应用启动入口注册上报器、忽略特定业务机器码并设置采样率：

```rust
App::new()
    .report_errors(|event: &kxed::report::ErrorEvent| eprintln!("{event:?}"))
    .dont_report(["conflict"])
    .report_sample(0.2)
```

当外部依赖报错但接口降级返回缓存数据（HTTP 仍返回 200，不会自动触发 5xx 上报）时，可在 `AppCtx`、`TaskCtx` 或 `ResidentCtx` 中手动上报任何实现 `CallFailure` 的错误：

```rust
match client.get(url).json::<Rates>().await {
    Ok(rates) => Ok(Json(rates)),
    Err(error) => {
        ctx.report(&error);
        Ok(Json(cached_rates))
    }
}
```

## 事件来源与隐私边界

| `ErrorOrigin` | 触发时机 | 附带定位字段与去重规则 |
| --- | --- | --- |
| `Http { method, route, status }` | HTTP handler 返回任意 5xx（含 504 超时） | 含 `code` 与 `request_id`；`AppErr::internal` 及 `?` 转换的底层错误附带源码 `location` |
| `Panic { surface }` | 请求或后台协程被 `catch_handler_panic` 截获 panic | 含触发行 `location`（HTTP 请求另带 `request_id`），同次请求不再重复产生 `Http` 500 事件 |
| `Task { name, status }` | 任务终态结算为 `failed`、`dead`（死信）或 `lost` | 持久任务在存储结算胜出后上报一次；因 panic 失败的任务仅在转入 `dead` 死信时上报一次 `Task` 事件 |
| `Event { name, handler }` | 领域事件订阅函数返回 `Err` | `durable` 订阅每次失败尝试各报一次；panic 归入 `Panic { surface: "event" }` |
| `Reported` | 业务代码显式调用 `ctx.report(&error)` | 取 `CallFailure::code` 与调用处 `location`，请求内调用自动附带 `request_id` |

投递与脱敏保障：

- **严格脱敏**：`ErrorEvent` 不包含错误消息正文、panic 文本或请求载荷，防止用户隐私外泄；开启 `otel` 且存在活跃 span 时自动附带 `trace_id`，便于结合 `request_id` 与 `location` 检索日志。
- **有界异步投递**：上报回调在独立后台线程 `kxed-error-report` 串行执行，绝不阻塞业务请求；缓冲队列上限 1024 条（满载丢弃新事件并递增 `kxed_error_report_drop_total`），回调自身 panic 时按限频记 error 日志且不递归重入；未注册上报器时零构造开销。
