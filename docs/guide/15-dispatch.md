# 等待函数结果

用 `#[dispatch]` 分发文本审核请求，检查正常结果、执行进程和业务错误。

## 编写审核接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-dispatch"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/review.rs`，定义业务错误 `ReviewError` 和带 `#[dispatch]` 的审核函数 `review`。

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

新建 `src/main.rs`，挂载 `/review` 路由（`reviewed_by` 返回实际执行该函数的进程 PID）。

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

预期输出（`<n>` 为执行该函数的进程 PID）：

```text output
{"words":4,"reviewed_by":<n>}
{"error":"text_blocked","message":"text contains spam","status":422,"failure":{"class":"settled","executed":true},"request_id":"..."}
```

第一条请求应返回 4 个词和工作进程 PID。第二条应返回 422 `text_blocked`。双进程验证见[报价示例](../../examples/result-dispatch/README.md)。

## 函数签名

首个参数是 `ctx: &AppCtx`。其余参数、返回值和错误需可序列化。函数不继承请求登录态，需要的用户信息须显式传入。

## 错误与分类

简单错误返回 `AppErr`。业务错误枚举派生 `CallFailure` 后，可以区分未执行、结果未知和确定失败，见[错误分类](../reference/SPEC.md#78-result-dispatch)。

## 自动重发

网络抖动或目标节点刚下线时，用 `CallRetry` 按错误分类自动重发：

```rust
const REVIEW_RETRY: kxed::error::CallRetry = kxed::error::CallRetry::new(3)
    .backoff(std::time::Duration::from_millis(100))
    .idempotent();

let reviewed = REVIEW_RETRY.run(|| review(&ctx, text.clone())).await;
```

未执行可重发。结果未知时只重试幂等操作。确定的业务失败直接返回。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 在 `#[dispatch]` 函数里调 `ctx.identity()` 总是 `None` | `#[dispatch]` 是纯粹的计算分发原语，不自动跨进程携带 HTTP 登录会话 | 在网关 handler 先完成鉴权再把用户 ID 当参数传入，或改用带 `dispatch` 属性的 Procedure |
| 编译提示返回类型不可作为 `#[dispatch]` 返回值 | 参数、返回值或错误类型未同时实现 `Serialize` 与 `Deserialize` | 给自定义返回与错误类型补上 `#[derive(Serialize, Deserialize)]` |
| 在运维子命令里调用返回 `503`（`NoExecutor`） | 单次子命令进程不启动工作池也不连入 Fabric 网格 | 子命令内改用 `ctx.submit(task).await?` 将异步工作交给常驻服务节点执行 |

继续阅读 [SPEC 第 7.8 节](../reference/SPEC.md#78-result-dispatch)、[SPEC 的跨能力调用一览](../reference/SPEC.md#121-跨能力调用一览)、[result-dispatch 示例](../../examples/result-dispatch/README.md)。
