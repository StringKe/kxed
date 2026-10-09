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

#[kxed::tokio::main]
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
| 同一实体的状态只在一个进程里修改 | Resident（[Resident](06-resident.md)） |

## 函数签名

`#[dispatch]` 标在一个 `async fn` 上，调用它就是一次 dispatch。函数首参必须是上下文 `ctx: &AppCtx`（参数名任意，类型路径可带前缀如 `&kxed::AppCtx`，末段必须是 `AppCtx`，类型别名不被接受）。

`async fn f(ctx: &AppCtx, x: T)` 调用写成 `f(&ctx, x).await`；生成的公开函数首参是 `&impl AsRef<AppCtx>`，`Ws`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx`、`ResidentCtx` 可以直接传，其余参数与声明一致，因此不能把它取成 fn 指针。

缺首参时编译失败，报 `#[dispatch] requires the first parameter to be the context; write ctx: &AppCtx`；首参按值传递、是 `&mut`、类型别名或末段不是 `AppCtx` 时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; the type path must end in `AppCtx`, a type alias is not accepted``。

调用时传入的是调用方的上下文，选路取自它所在的 runtime，runtime 不在运行态时返回 503 `dispatch_unavailable`，调用期限取所选 route 的 `dispatch.timeout`。函数体内的首参是执行进程的上下文，本机与远端执行都不带调用方的请求身份。`N=1` 时函数在本进程执行。`N>1` 时框架选一个有执行资格的进程执行，`tasks.execution.enabled = false` 的进程只发起调用、不执行。业务代码里没有节点身份。

## 错误与分类

其余参数与返回值经 postcard 编码，所以类型要实现 `Serialize` 与 `Deserialize`。返回值必须是 `Result<T, E>`，`E` 还要实现 `From<kxed::DispatchError>`；要用下文的 `CallRetry` 重发，`E` 还要实现 `kxed::CallFailure`（连同它要求的 `Debug`、`Display` 与 `std::error::Error`）。错误有两个来源：

- 业务错误是函数自己返回的 `Err(E)`。执行进程把它原样送回，调用方拿到同一个枚举值。
- 框架错误是选路、传输和超时这类失败，类型是 `DispatchError`，经 `From<DispatchError>` 转成 `E`。

错误枚举用 `#[derive(kxed::CallFailure)]` 按变体声明分类，不手写 `code`、`class` 与 `may_have_executed`：`#[call_failure(code = "..")]` 的业务变体缺省是 `Settled` 且 `may_have_executed()` 为真，因为函数跑过才会返回它；执行前就拒绝的变体加 `executed = false`，可重发的写 `class = not_executed`。

`#[call_failure(transparent, from)]` 的变体沿用内层 `DispatchError` 的分类，并生成 `From<DispatchError>`。`status = 422` 声明转成 `AppErr` 时的状态码，任一变体写了它，derive 就生成保留分类的 `From<ReviewError> for AppErr`，handler 直接 `?`；`message = ".."` 生成 `Display` 与 `std::error::Error`，`{word}` 取命名字段，`{0}` 取元组字段。

`E = AppErr` 也可以：框架错误转成的 `AppErr` 保留状态码、code 与分类，`dispatch_panic` 的 500 仍是 `Indeterminate`，`may_have_executed()` 为真。函数自己用 `AppErr::new` 返回的业务错误没有这份记录，按状态码分类。

4xx 是 `may_have_executed()` 为假的 `Settled`；500 的 `class()` 也是 `Settled`，但 `retry_class()` 是 `Indeterminate`、`may_have_executed()` 为真，因为 500 分不出确定性错误与提交副作用后的故障。

调用方要按「已执行」处理业务错误时用上面的错误枚举，加 `status` 后它到 `AppErr` 的转换也保留这个分类。

`DispatchError` 转成 `AppErr` 时带 code，code 是 `dispatch_` 加变体名的 snake_case，例如 `NoExecutor` 是 `dispatch_no_executor`。`class()` 给出能否重发：

| `DispatchError` | 状态码 | 分类 |
|---|---|---|
| `Unavailable`、`NoExecutor` | 503、503 | `NotExecuted`，可以退避后重发；`NoExecutor` 表示此刻没有接纳新工作的执行进程，执行进程加入后重发可成功 |
| `TooLarge`、`Encode`、`Decode`、`NotRegistered` | 413、500、500、500 | `Settled`，重发得到同样结果 |
| `Timeout`、`Interrupted`、`ReplyUndeliverable`、`ReplyUndecodable`、`ReplyEncode`、`Panic`、`Failed` | 504、502、502、502、500、500、500 | `Indeterminate`，函数可能已执行，只有幂等调用可以重发 |

## 重发

重发不用手写循环。`CallRetry` 按分类决定：`NotExecuted` 总是重发，`Indeterminate` 只在声明幂等时重发，`Settled` 不重发，第 n 次失败后等 `backoff × n`。构造函数是 `const fn`，可以写成常量：

```rust
const REVIEW_RETRY: kxed::CallRetry = kxed::CallRetry::new(3)
    .backoff(std::time::Duration::from_millis(100))
    .idempotent(true);

let reviewed = REVIEW_RETRY.run(|| review(&ctx, text.clone())).await;
```

`run` 返回 `Result<Retried<T>, Retried<E>>`，`Retried` 带 `value` 与实际调用次数 `attempts`。完整写法见 [result-dispatch 示例](../../examples/result-dispatch/README.md) 的 `QUOTE_RETRY`。

## 参考

- [SPEC 第 7.8 节](../SPEC.md#78-result-dispatch)：Result dispatch 合同
- [SPEC 的跨能力调用一览](../SPEC.md#121-跨能力调用一览)：全部出站调用的入口、错误类型与分类到状态码的映射
- [result-dispatch 示例](../../examples/result-dispatch/README.md)：网关与 worker 分开部署
