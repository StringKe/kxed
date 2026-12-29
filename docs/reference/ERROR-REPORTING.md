# 错误上报

[参考手册](README.md)

`App::report_errors` 接收脱敏的 `ErrorEvent`。HTTP 5xx、panic、后台任务失败和事件订阅错误会自动上报。

需要改变返回给调用方的错误内容时，使用[错误响应格式化](ERRORS.md)。需要保留业务操作历史时，使用[审计记录](AUDIT.md#记录业务操作)。这里的上报会采样，过载时也可能丢弃事件。

## 快速上手

示例忽略 `conflict`，其余错误按 20% 采样。

<!-- 不编译：只展示注册方式，需放进应用入口 -->
```rust,ignore
App::new()
    .report_errors(|event: &kxed::report::ErrorEvent| eprintln!("{event:?}"))
    .dont_report(["conflict"])
    .report_sample(0.2)
```

外部服务失败后改用缓存返回 200 时，用 `ctx.report(&error)` 主动上报。错误类型需实现 `CallFailure`，[HTTP 客户端](../../crates/plugins/docs/HTTP-CLIENT.md)的错误已经实现。

<!-- 不编译：Rates 与 cached_rates 由应用提供 -->
```rust,ignore
async fn rates(ctx: AppCtx) -> Result<Json<Rates>, AppErr> {
    let request = ctx.http()?.get("https://rates.example.com/latest");
    match request.receive_json::<Rates>().await {
        Ok(rates) => Ok(Json(rates)),
        Err(error) => {
            ctx.report(&error);
            Ok(Json(cached_rates()))
        }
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

## 没有注册回调时的日志

不注册 `App::report_errors` 也能在 `error` 日志里看到后台失败。

| 失败 | 日志 | 字段 |
| --- | --- | --- |
| 任务结算为 `failed`、`dead` 或 `lost` | `Task failed`，注册回调后不写。接管次数用尽的 `lost` 另有自己的一条，始终写 | `task_id`、`name`、`status`、`code`、`error` |
| 事件订阅函数返回 `Err` | `event subscriber returned an error`，按事件限频，始终写 | `event_name`、`handler`、`error`、`suppressed` |
| `durable` 订阅用尽重试 | 按投递任务写 `Task failed`，`error` 里有事件名与订阅者名。中途失败的尝试不写 | 同任务 |
| panic | 由截获处写一条，始终写 | 源码 `location`，任务另带 `task_id` 与 `name` |

- `error` 取业务错误的 `CallFailure` 文本，错误类型是 `String` 时取原文，最长 1024 字节。其他没有实现 `CallFailure` 的类型只写 `business error without CallFailure`。
- `AppErr::internal` 的原文不进这条日志，`error` 只有 `internal error`。原文在产生处的 `handler internal error` 日志里。panic 文本同样不写。

## 定位漏报

1. 确认发生的是自动上报范围内的错误，或者业务已调用 `ctx.report`。例如业务返回 400 时，不能仅凭 HTTP 状态期待自动事件。
2. 检查 `dont_report` 是否命中错误码，再查 `report_sample`。默认全部上报，`0.0` 全部跳过。超出 `0.0..=1.0` 或传入非有限值时，预检和启动都会失败。
3. 在同一进程启动多个应用时，最后启动的应用会替换进程级上报设置。新应用没有注册回调时会清除上一份设置。测试上报逻辑时避免多个应用同时安装不同回调。
4. `kxed-error-report` 线程依次调用已注册的回调。1024 条缓冲用完后丢弃新事件，计入 `kxed_error_report_drop_total`。回调自身 panic 会记录限频日志，其他回调仍可继续处理。耗时的网络发送可转交有界队列。
5. 事件省略错误正文、panic 文本和请求载荷。用 `request_id` 和 `location` 查日志。启用 `otel` 且存在活动 span 时还会附带 `trace_id`。显式指定状态码的 `AppErr::new` 等错误可能没有源码位置。
