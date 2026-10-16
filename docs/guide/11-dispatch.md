# Result dispatch：等一次函数结果

本篇给聊天消息加一道审核：用 `#[dispatch]` 声明一个函数，调用方当场等结果，含屏蔽词的消息返回业务错误 `text_blocked`。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-dispatch"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/review.rs`：

```rust
use kxed::prelude::*;

const BLOCKED: [&str; 2] = ["spam", "scam"];

#[derive(Serialize, Deserialize)]
pub(crate) struct Review {
    words: usize,
    reviewed_by: u32,
}

/// 业务错误是函数执行后的确定结局，重发得到同一结果；框架错误按 `DispatchError` 自己的分类。
#[derive(Debug, Serialize, Deserialize, kxed::CallFailure)]
pub(crate) enum ReviewError {
    #[call_failure(code = "text_blocked", status = 422, message = "text contains {word}")]
    Blocked { word: String },
    #[call_failure(transparent, from)]
    Dispatch(DispatchError),
}

/// 只读检查，重复执行没有副作用，调用方遇到超时也可以重发。
#[dispatch]
pub(crate) async fn review(_ctx: &AppCtx, text: String) -> Result<Review, ReviewError> {
    if let Some(word) = text.split_whitespace().find(|word| BLOCKED.contains(word)) {
        return Err(ReviewError::Blocked {
            word: word.to_owned(),
        });
    }
    Ok(Review {
        words: text.split_whitespace().count(),
        reviewed_by: std::process::id(),
    })
}

#[derive(Deserialize)]
pub(crate) struct ReviewRequest {
    text: String,
}

pub(crate) async fn check(
    ctx: AppCtx,
    Json(request): Json<ReviewRequest>,
) -> Result<Json<Review>, AppErr> {
    Ok(Json(review(&ctx, request.text).await?))
}
```

`src/main.rs`：

```rust
mod review;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/review", post(review::check));
        })
        .run()
        .await
}
```

`Review::reviewed_by` 记录执行进程的 pid，用来观察调用在哪个进程执行。

## 验证

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"see you at noon"}' http://127.0.0.1:8080/review; echo
curl --silent -H 'content-type: application/json' -d '{"text":"cheap spam here"}' http://127.0.0.1:8080/review; echo
```

预期输出（`<n>` 是执行进程的 pid，单进程时就是本进程）：

```text output
{"words":4,"reviewed_by":<n>}
{"error":"text_blocked","message":"text contains spam"}
```

按 [跑多进程](10-cluster.md) 起两个进程后，请求 8080 的审核可能在进程 B 上执行，`reviewed_by` 是 B 的 pid；第二条请求的业务错误跨进程后仍是同一个 `text_blocked`。网关只发起调用、worker 专门执行的部署，以及按 code 重发的完整写法，见 [result-dispatch 示例](../../examples/result-dispatch/README.md)。

## 何时用 dispatch

有些计算要当场拿到结果，又不该占用接入进程，例如消息审核、报价和风控评分。

| 需求 | 选择 |
|---|---|
| 等一次函数结果，失败要知道原因 | Result dispatch |
| 后台执行，要能查询、取消、重试和持久化 | Task（[后台任务](04-tasks.md)） |
| 只通知，不等结果 | Event（[Event 订阅](07-events.md)） |
| 同一实体的状态只在一个进程里修改 | Resident（[Resident](06-residents.md)） |

## 函数签名

`#[dispatch]` 标在一个 `async fn` 上，首参写 `ctx: &AppCtx`，调用写成 `review(&ctx, text).await`。带 `AppCtx` 的上下文都能当首参传进去，可传的上下文见 [SPEC 的上下文表](../SPEC.md#51-http)；首参写错时编译报错会直接给出改法，完整规则见 [SPEC 第 7.8 节](../SPEC.md#78-result-dispatch)。

调用方的上下文只用来选路，函数体里的 `ctx` 是执行进程的上下文，不带调用方的请求身份：`ctx.identity()` 总是 `None`，[`require_role` 与 `require_permission`](13-auth.md#角色与权限) 总是返回 401，授权在调用方的 handler 里做完，需要的用户 id 作为参数传入。`N=1` 时函数在本进程执行；`N>1` 时框架挑一个有执行资格的进程，`tasks.execution.enabled = false` 的进程只发起调用。业务代码里没有节点身份。

函数改名后，还在跑旧版本的进程找不到它；改名时写上 `#[dispatch(name = "旧函数名")]`，规则见 [SPEC 的跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)。

## 错误与分类

除首参外的参数与返回值都要实现 `Serialize` 与 `Deserialize`，编码规则见 [SPEC 的载荷编码与兼容](../SPEC.md#710-载荷编码与兼容)。返回值写 `Result<T, E>`，`E` 要实现 `From<DispatchError>`；写成 `Result<T>` 这类单参数别名也能编译。本机调用与跨进程调用遵守同一份编码与上限，结局相同，见 [SPEC 第 7.8 节](../SPEC.md#78-result-dispatch)；要用下文的 `CallRetry` 重发，`E` 还要实现 `kxed::CallFailure`。错误有两个来源：

- 业务错误是函数自己返回的 `Err(E)`。执行进程把它原样送回，调用方拿到同一个枚举值。
- 框架错误是选路、传输和超时这类失败，类型是 `DispatchError`，经 `From<DispatchError>` 转成 `E`。

错误枚举用 `#[derive(kxed::CallFailure)]` 按变体声明分类，不手写 `code`、`class` 与 `may_have_executed`：`#[call_failure(code = "..")]` 的业务变体缺省是 `Settled` 且 `may_have_executed()` 为真，因为函数跑过才会返回它；执行前就拒绝的变体加 `executed = false`，可重发的写 `class = not_executed`。

`#[call_failure(transparent, from)]` 的变体沿用内层 `DispatchError` 的分类，并生成 `From<DispatchError>`。`status = 422` 声明转成 `AppErr` 时的状态码，任一变体写了它，derive 就生成保留分类的 `From<ReviewError> for AppErr`，handler 直接 `?`；`message = ".."` 生成 `Display` 与 `std::error::Error`，`{word}` 取命名字段，`{0}` 取元组字段。

`E = AppErr` 也可以：框架错误转成的 `AppErr` 保留状态码、code 与分类。函数自己用 `AppErr::new` 返回的错误没有记录分类，按状态码推出：503 是 `NotExecuted`，其余 5xx 是 `Indeterminate`，4xx 是 `Settled`。调用方要按「已执行」处理业务错误时用上面的错误枚举。

`DispatchError` 转成 `AppErr` 时带 code，例如 `NoExecutor` 是 503 `dispatch_no_executor`。常见的三类：

- `Unavailable`、`NoExecutor` 是 `NotExecuted`，函数没跑，退避后重发即可。运维命令的命令进程里调用 `#[dispatch]` 函数总是 `NoExecutor`，见 [命令进程里各能力的结局](09-commands.md#命令进程里各能力的结局)。
- `TooLarge`、`Encode` 这类是 `Settled`，重发得到同样结果，要改参数或类型。
- `Timeout`、`Panic` 这类是 `Indeterminate`，函数可能已执行，只有幂等调用可以重发。

每个变体的状态码、code 与分类见 [SPEC 第 5.1 节](../SPEC.md#51-http) 的 `DispatchError` 表。

## 重发

重发不用手写循环。`CallRetry` 按分类决定：`NotExecuted` 总是重发，`Indeterminate` 只在写了 `.idempotent()` 时重发，`Settled` 不重发，第 n 次失败后等 `backoff × n`。构造函数是 `const fn`，可以写成常量：

```rust
const REVIEW_RETRY: kxed::error::CallRetry = kxed::error::CallRetry::new(3)
    .backoff(std::time::Duration::from_millis(100))
    .idempotent();

let reviewed = REVIEW_RETRY.run(|| review(&ctx, text.clone())).await;
```

`run` 返回 `Result<T, E>`：成功时是值，失败时是最后一次的错误，错误类型与被调用的函数相同，handler 里直接写 `REVIEW_RETRY.run(..).await?`。需要实际调用次数时用 `run_counted`，返回 `Result<Retried<T>, Retried<E>>`，`Retried` 带 `value` 与 `attempts`。完整写法见 [result-dispatch 示例](../../examples/result-dispatch/README.md) 的 `QUOTE_RETRY`。

## 参考

- [SPEC 第 7.8 节](../SPEC.md#78-result-dispatch)：Result dispatch 合同
- [SPEC 的跨能力调用一览](../SPEC.md#121-跨能力调用一览)：全部出站调用的入口、错误类型与分类到状态码的映射
- [result-dispatch 示例](../../examples/result-dispatch/README.md)：网关与 worker 分开部署
