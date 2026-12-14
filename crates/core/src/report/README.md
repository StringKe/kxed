# 错误上报

`App::report_errors` 接收脱敏的 `ErrorEvent`。HTTP 5xx、panic、后台任务失败和事件订阅错误会自动上报。

## 快速上手

示例忽略 `conflict`，其余错误按 20% 采样。

```rust
App::new()
    .report_errors(|event: &kxed::report::ErrorEvent| eprintln!("{event:?}"))
    .dont_report(["conflict"])
    .report_sample(0.2)
```

外部服务失败后改用缓存返回 200 时，用 `ctx.report(&error)` 主动上报。错误类型需实现 `CallFailure`。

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

## 定位漏报

- 先查忽略列表和采样率。回调由 `kxed-error-report` 线程串行执行，1024 条缓冲用完后丢弃新事件，计入 `kxed_error_report_drop_total`。
- 回调自身发生 panic 时只记录限频日志，不再递归上报。
- 事件省略错误正文、panic 文本和请求载荷。用 `request_id` 和 `location` 查日志。启用 `otel` 且存在活动 span 时还会附带 `trace_id`。
