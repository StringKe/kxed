# 等待函数结果

发帖前需要先拿到审核结论，用 `#[dispatch]` 把检查交给可用的执行进程，原请求等待结果。分别提交普通文本和命中拦截词的文本，观察两种响应。

## 编写审核接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-dispatch"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/review.rs`。`check` 负责读写 HTTP 消息，`review` 只接收要检查的文本。`ReviewError` 保留命中的词，也能直接转交执行进程不可用、调用超时等分发错误，让调用方判断下一步。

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

新建 `src/main.rs`，挂载 `/review` 路由。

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

## 验证

运行 `cargo run`，另开终端分别提交正常文本和含 `spam` 的文本。第二条命令用 `...` 替换每次请求都会变化的 `request_id`。

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"see you at noon"}' http://127.0.0.1:8080/review; echo
curl --silent -H 'content-type: application/json' -d '{"text":"cheap spam here"}' http://127.0.0.1:8080/review \
  | sed 's/"request_id":"[^"]*"/"request_id":"..."/'; echo
```

第一条应返回 4 个词，`<n>` 是实际执行 `review` 的进程 PID。第二条应返回 422 和命中的词。

```text output
{"words":4,"reviewed_by":<n>}
{"error":"text_blocked","message":"text contains spam","status":422,"failure":{"class":"settled","executed":true},"request_id":"..."}
```

`executed: true` 表示审核函数确实运行了。`class: "settled"` 表示已经有明确结论，原样重发仍会被拒绝。把 `spam` 换成 `tea` 再试，应该返回 3 个词。

本例按空白分词，区分大小写。`Spam` 和 `spam!` 都不会命中，实际审核要另行确定大小写、标点和语言规则。这里只启动一个进程，看到相同 PID 属于预期。要确认请求和执行能落在不同进程，见[双进程报价示例](../../examples/result-dispatch/README.md)。

## 函数签名

首个参数是 `ctx: &AppCtx`。其余参数、返回值和错误需要能序列化和反序列化，因为它们可能跨进程传输。分发函数不继承请求的登录身份。需要按用户或租户审核时，先在 HTTP 入口鉴权，再传入经过核实的标识。

## 错误与分类

简单错误可返回 `AppErr`。本例给 `ReviewError` 派生 `CallFailure`，让 `Blocked` 返回业务错误码，同时用 `transparent` 保留 `DispatchError` 的原始分类。

| 调用结果 | 处理方式 |
| --- | --- |
| 503 `dispatch_no_executor` | 本次没有执行。检查是否有常驻进程接收分发，恢复后重试 |
| 504 `dispatch_timeout` | 没拿到结果，审核可能已执行。只读操作可重试，写操作先按业务键查结果 |
| 422 `text_blocked` | 审核明确拒绝。提示用户修改文本 |

## 自动重发

要让 `check` 在网络抖动时自动重试，保留原函数签名，把函数体换成下面这段。每次调用 `review` 都传入同一份文本。

```rust
const REVIEW_RETRY: kxed::error::CallRetry = kxed::error::CallRetry::new(3)
    .backoff(std::time::Duration::from_millis(100))
    .idempotent();

let text = request.text;
let reviewed = REVIEW_RETRY.run(|| review(&ctx, text.clone())).await;
Ok(Json(reviewed?))
```

`new(3)` 包含首次调用，最多补两次。两次等待的上限依次是 100 毫秒和 200 毫秒，框架在上限的一半到上限之间随机取值，避免多个调用方同时重发。默认只重试确认未执行的调用。这里的审核只读，所以用 `.idempotent()` 允许在结果未知时重试。这个声明不会替应用去重，`text_blocked` 仍会直接返回。

分发调用没有供客户端事后查询的任务 ID。需要请求结束后继续查进度，或重启后从断点恢复时，改用[持久化任务](10-tasks.md#提交与结果)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 在 `#[dispatch]` 函数里调 `ctx.identity()` 总是 `None` | `#[dispatch]` 函数可能在本机或别的节点执行，两种情况都不携带 HTTP 登录会话 | 在 HTTP handler 里先完成鉴权再把用户 ID 当参数传入，或改用带 `dispatch` 属性的 Procedure |
| 编译提示返回类型不可作为 `#[dispatch]` 返回值 | 参数、返回值或错误类型未同时实现 `Serialize` 与 `Deserialize` | 给自定义返回与错误类型补上 `#[derive(Serialize, Deserialize)]` |
| 在运维子命令里调用返回 `503`（`NoExecutor`） | 单次子命令进程不启动工作池，也不加入集群 | 子命令内改用 `ctx.submit(task).await?` 将异步工作交给常驻服务节点执行 |

继续阅读 [SPEC 第 7.8 节](../reference/SPEC.md#78-result-dispatch)、[SPEC 的跨能力调用一览](../reference/SPEC.md#121-跨能力调用一览)、[result-dispatch 示例](../../examples/result-dispatch/README.md)。
