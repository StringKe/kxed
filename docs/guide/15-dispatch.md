# 等待函数结果

需要把文本审核、实时报价、风控打分这类计算分摊给工作实例执行并当场拿到返回值时，给异步函数加上 `#[dispatch]` 就能像普通函数一样直接调用。本篇实现一个敏感词审核接口，演示正常返回与业务错误的跨实例透传。

一次 `#[dispatch]` 调用的流转如下：

```mermaid
flowchart LR
    c["客户端"] --> g["网关实例收到请求<br/>调用 review(&ctx, text)"]
    g --> w["空闲工作实例<br/>执行 review 函数体"]
    w -->|"返回 Ok(Review) 或 Err(ReviewError)"| g
    g --> c
```

## 写代码

第 1 步：新建 `Cargo.toml`：

```toml
[package]
name = "guide-dispatch"
version = "0.0.18-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.18-alpha"
```

第 2 步：新建 `src/review.rs`，定义业务错误 `ReviewError` 和带 `#[dispatch]` 的审核函数 `review`：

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

第 3 步：挂载 `/review` 路由（`reviewed_by` 返回实际执行该函数的进程 PID），写 `src/main.rs`：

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

运行 `cargo run`，另开终端分别提交正常文本和带屏蔽词 `spam` 的文本（约定见 [怎么读](README.md#怎么读)）：

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"see you at noon"}' http://127.0.0.1:8080/review; echo
curl --silent -H 'content-type: application/json' -d '{"text":"cheap spam here"}' http://127.0.0.1:8080/review; echo
```

预期输出（`<n>` 为执行该函数的进程 PID）：

```text output
{"words":4,"reviewed_by":<n>}
{"error":"text_blocked","failure":{"class":"settled","executed":true},"message":"text contains spam","status":422}
```

正常文本返回词数和工作实例 PID；命中敏感词时准确返回 422 `text_blocked`，不会被包成笼统的 500。按 [多实例集群](16-cluster.md) 启动双实例后，打到网关实例的请求会自动挑空闲工作实例计算并把结果带回（网关与计算节点分离部署见 [result-dispatch 示例](../../examples/result-dispatch/README.md)）。

## 怎么选后台能力

| 你的业务场景 | 用哪个能力 |
|---|---|
| 当场等函数算完拿返回值，不想占网关 CPU | `#[dispatch]`（本篇） |
| 放进后台慢慢跑，要落库、查进度、取消或失败重试 | Task（[后台任务](10-tasks.md)） |
| 只发一条通知触发下游动作，不等结果 | Event（[事件](12-events.md)） |
| 同一个房间或账户的内存状态必须在唯一节点串行读写 | Resident（[有状态房间](14-residents.md)） |

## 函数签名

编写 `#[dispatch]` 函数的四条规则（完整合同见 [SPEC 第 7.8 节](../SPEC.md#78-result-dispatch)）：

- 首个参数固定为 `ctx: &AppCtx`：任何能拿到 `AppCtx` 的地方都能直接调 `review(&ctx, text).await`（见 [上下文表](../SPEC.md#51-http)）。
- 实例分流：单实例下直接在本地运行；多实例下挑开启了执行资格的实例运行（设了 `tasks.execution.enabled = false` 的纯网关实例只发不跑）。
- 不自动带登录态：函数内的 `ctx.identity()` 恒为 `None`，权限校验在调用方做完后把用户 ID 当普通参数传进去（若需要自动透传登录身份，改用带 `dispatch` 参数的 `#[query]` 或 `#[mutation]`，见 [执行位置](../SPEC.md#执行位置)）。
- 重构改名兼容：改函数名时加上 `#[dispatch(name = "旧函数名")]`，避免滚动升级期间新旧节点找不到函数（见 [跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)）。

## 错误与分类

除 `&AppCtx` 外的参数、返回值和错误类型都要支持跨实例传输（需实现 `Serialize` 与 `Deserialize`，见 [载荷编码与兼容](../SPEC.md#710-载荷编码与兼容)）：

- 简单场景直接返回 `Result<T, AppErr>`：框架错误保留原分类，自己构造的 `AppErr` 按状态码归类（503 算未执行、其余 5xx 算结果未知、4xx 算确定失败）。
- 自定义错误枚举派生 `kxed::CallFailure`：业务分支标 `#[call_failure(code = "..", status = 422, message = "..")]`（默认算已执行的确定结局 `Settled`，并自动生成转 `AppErr` 实现）；另留一个 `#[call_failure(transparent, from)]` 分支承接框架层 `DispatchError`。
- 框架层 `DispatchError` 的三类结局（映射表见 [SPEC 第 5.1 节](../SPEC.md#51-http)）：
  - 未执行（`NotExecuted`）：`Unavailable`、`NoExecutor`（如在运维命令进程里调用，见 [命令进程里各能力的结局](04-commands.md#命令进程里各能力的结局)），函数根本没跑，可放心重试。
  - 确定失败（`Settled`）：`TooLarge`、`Encode`，重发也一样失败，需修参数。
  - 结果未知（`Indeterminate`）：`Timeout`、`Panic`，函数可能跑了一半，只有只读或幂等函数才能重发。

## 自动重发

网络抖动或目标节点刚下线时，用 `CallRetry` 按错误分类自动重发：

```rust
const REVIEW_RETRY: kxed::error::CallRetry = kxed::error::CallRetry::new(3)
    .backoff(std::time::Duration::from_millis(100))
    .idempotent();

let reviewed = REVIEW_RETRY.run(|| review(&ctx, text.clone())).await;
```

- 重发条件：未执行错误总是重发；加了 `.idempotent()` 后超时等结果未知错误也会重发；422 等业务确定错误绝不重发（第 `n` 次失败后退避 `backoff × n`；需要知道实际试了几次用 `run_counted`）。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 在 `#[dispatch]` 函数里调 `ctx.identity()` 总是 `None` | `#[dispatch]` 是纯粹的计算分发原语，不自动跨进程携带 HTTP 登录会话 | 在网关 handler 先完成鉴权再把用户 ID 当参数传入，或改用带 `dispatch` 属性的 Procedure |
| 编译提示返回类型不可作为 `#[dispatch]` 返回值 | 参数、返回值或错误类型未同时实现 `Serialize` 与 `Deserialize` | 给自定义返回与错误类型补上 `#[derive(Serialize, Deserialize)]` |
| 在运维子命令里调用返回 `503`（`NoExecutor`） | 单次子命令进程不启动工作池也不连入 Fabric 网格 | 子命令内改用 `ctx.submit(task).await?` 将异步工作交给常驻服务节点执行 |

## 参考

- [SPEC 第 7.8 节](../SPEC.md#78-result-dispatch)：Result dispatch 完整合同
- [SPEC 的跨能力调用一览](../SPEC.md#121-跨能力调用一览)：各出站调用错误类型与 HTTP 状态码对照表
- [result-dispatch 示例](../../examples/result-dispatch/README.md)：接入网关与计算节点分离部署示例
