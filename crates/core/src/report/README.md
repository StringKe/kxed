# kxed_core::report

错误上报合同。应用用 `App::report_errors` 注册 `ErrorReporter`，这是唯一的注册写法；框架在下列位置产生 `ErrorEvent` 交给它，业务代码用 `ctx.report(&error)` 上报自己处理掉的失败。

```rust
App::new()
    .report_errors(|event: &kxed::report::ErrorEvent| eprintln!("{event:?}"))
    .dont_report(["conflict"])
    .report_sample(0.2)
```

上游故障后降级返回缓存值时，请求本身成功，不会产生 `Http` 事件，这时手动上报，对应 Laravel 的 `report($e)`：

```rust
match client.get(url).json::<Rates>().await {
    Ok(rates) => Ok(Json(rates)),
    Err(error) => {
        ctx.report(&error);
        Ok(Json(cached_rates))
    }
}
```

`ctx.report` 接受任何实现 `CallFailure` 的错误（`AppErr`、`HttpClientError`、Task 与 Resident 的错误等），`AppCtx` 与 `TaskCtx`、`ResidentCtx` 等上下文都能调用。`ErrorReporting` 是 App 组装用的内部类型，不从文档导出。

## 事件来源

| `ErrorOrigin` | 产生位置 | 字段 |
|---|---|---|
| `Http { method, route, status }` | handler 返回任何 5xx（含 504 超时） | `code` 为 `AppErr` 的 code，`request_id` 为本请求的 id；`AppErr::internal` 与 `?` 转来的字符串、io、配置错误带 `location` |
| `Panic { surface }` | `catch_handler_panic` 兜住的 panic（`task`、`event`、`resident`、`plugin`、`command`，同步回调为 `callback`）；HTTP、WebSocket、TCP、UDP、dispatch handler 的 panic（surface 为协议名） | `location` 是 panic 的位置；HTTP 请求带 `request_id`；同一请求的 500 不再产生 `Http` 事件 |
| `Task { name, status }` | Task 终态为 `failed`（`Err` 结算）、`dead`（进入死信）或 `lost`（反复接管后放弃） | 持久任务在存储 finish 胜出后才上报，重领不会重复；panic 结算的 `failed` 不产生 `Task` 事件 |
| `Event { name, handler }` | Event 订阅者返回 `Err`；durable 订阅者每次失败投递各报一次 | 订阅者 panic 走 `Panic { surface: "event" }` |
| `Reported` | 业务调用 `ctx.report(&error)` | `code` 为错误的 `CallFailure::code`，`location` 是调用 `report` 的那一行，带请求时有 `request_id` |

事件不带 `AppErr` message、panic payload 与请求体，这些由业务填写，可能含用户数据。`location` 是源码位置 `file:line:column`，不含业务数据：没有 code 的 500 在告警系统里按它归并，再用 `request_id` 到日志里找 `handler internal error` 那一行的原文。显式写状态码的 `AppErr::new(..)`、Task 与 Event 的失败没有 `location`，给它们写 `with_code`。`trace_id` 只在 `otel` 构建装了 trace 钩子且当前执行点有 trace 时存在。

Task 的 panic 每次 attempt 报一条 `Panic { surface: "task" }`。任务因 panic 结算为 `failed` 时不再报 `Task`，一次故障只有一条事件，与 HTTP 的 panic 不再产生 `Http` 事件一致；声明了死信的任务进入死信时仍报 status 为 `dead` 的 `Task`，它表示有一条死信等待处理。

## 投递

- reporter 在名为 `kxed-error-report` 的专用线程上逐条串行调用，不阻塞请求、Task 与 Event。
- 队列上限 1024 条。写满时丢弃新事件，计入 `kxed_error_report_dropped_total`；注册了 reporter 的进程在启动后以 0 导出这个计数。
- reporter panic 时跳过这条事件，写一条限频的 error 日志，不再上报成新事件。
- `dont_report` 按 code 过滤，`report_sample` 按比例抽样，都在入队前判断。`report_sample` 超出 `0..=1` 时 `start` 与 `config check` 同样失败。
- 进程内同时只运行一个 App，`App::start` 用本 App 的设置替换上一个 App 的设置。没有 reporter 时不构造事件。
