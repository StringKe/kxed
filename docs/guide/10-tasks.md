# 后台任务

给 `/digest` 一段文本，后台任务按空白字符分隔单词，接口等到任务完成再返回词数。用同一条请求分别检查计算结果和任务提交次数。

## 编写分词任务和接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-tasks"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/jobs.rs`。`WordCount` 保存任务要用的文本，运行时可以把它序列化后交给工作进程。`DigestRequest` 和 `DigestResponse` 则定义 HTTP 请求与响应，客户端无需了解队列中的任务格式。

```rust
use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
pub(crate) struct WordCount {
    text: String,
}

#[task]
impl NormalTask for WordCount {
    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> {
        u32::try_from(self.text.split_whitespace().count())
            .map_err(|_| AppErr::unprocessable("text has too many words"))
    }
}

#[derive(Deserialize)]
pub(crate) struct DigestRequest {
    text: String,
}

#[derive(Serialize)]
pub(crate) struct DigestResponse {
    words: u32,
}

pub(crate) async fn digest(
    ctx: AppCtx,
    Json(request): Json<DigestRequest>,
) -> Result<Json<DigestResponse>, AppErr> {
    let words = ctx
        .submit(WordCount { text: request.text })
        .await?
        .output()
        .await?;
    Ok(Json(DigestResponse { words }))
}
```

新建 `src/main.rs`，挂载路由并启动服务。

```rust
mod jobs;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/digest", post(jobs::digest));
        })
        .run()
        .await
}
```

## 验证

运行 `cargo run`，另开终端发送请求。

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"one two three"}' http://127.0.0.1:8080/digest; echo
```

预期输出如下。

```text output
{"words":3}
```

把 `text` 换成 `"  one   two  "`，结果应为 2。只传空白字符时应为 0。连续空白不会增加词数，没有空格的中文短句会算作一个词。

这个请求经过两次等待。`submit` 成功只说明队列收到了任务，`output()` 成功才有词数。接口迟迟没有返回时，先查工作进程是否在领取任务。反复请求 `/digest` 会继续提交新任务。

## 声明参数与改名

`#[task(name = "word-count")]` 固定存储名，`#[task(encrypted)]` 加密输入。改名时先处理[队列里的旧任务](../reference/SPEC.md#712-跨进程名字与改名)。

## 提交与结果

导出大型报表时，请求可能等不到任务结束。可以在 `ctx.submit(task).await?` 返回 `TaskHandle` 后，把 `handle.id()` 交给客户端。另设查询接口，先核对任务归属，再用 `ctx.lookup_task::<WordCount>(id).await?` 找回句柄。示例中的 `/digest` 没有提供这个查询接口。

本例在进程内执行。需要重启后查询，或把接收请求和执行任务拆成两个进程时，改用[持久存储](../../crates/runtime/docs/TASK-STORAGE.md)。两端应连接同一后端，使用相同的命名空间，且至少一个工作进程可以领取对应队列的任务。

同时提交同一类型的任务时，`ctx.submit_all(tasks).await?` 按输入顺序返回句柄，一次最多 1000 条。内置 SQL 和 Redis 存储分别用单个事务和单次脚本接纳整批任务。内存模式逐条接纳，中途失败不会撤回前面的任务。批量入队成功后，仍要分别检查每个任务的执行结果。

| 调用 | 结果 |
| --- | --- |
| `status().await` | 立即读取当前状态 |
| `output().await` | 等待结果，失败时返回 `AppErr` |
| `outcome().await` | 区分成功、失败、取消和超时 |
| `cancel().await` | 请求取消。只丢弃句柄不会取消任务 |

## 重试与错误分类

任务默认只尝试一次。统计词数可以重复计算，扣款则要先区分「请求没发出」和「请求已发出但没收到回执」。普通重试策略只重试 `NotExecuted`。自定义错误通过 [CallFailure](../reference/GLOSSARY.md#失败分类) 报告能否重试。

若使用 `#[task(retry = "at_least_once")]`，结果未知的调用也可能再执行。让接收方用 `ctx.delivery_key()` 识别同一次投递，并把处理记录和业务变化一起保存。仅在提交端去重，无法防止工作进程重试时重复扣款。

## 断点续跑与滚动交还

每批完成后调用 `ctx.checkpoint(&cursor).await?`。检测到 `ctx.is_draining()` 时用 `ctx.yield_for_handoff(&cursor).await` 交还任务。新实例通过 `ctx.last_checkpoint()` 读取进度。参见[重试与幂等](../../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等)。

部署前可按[任务排空与恢复](../how-to/OPERATIONS.md#任务排空与恢复)练习一次交接。先查在途数，再触发预排空。接手实例应从最后一次成功保存的位置继续，遇到已完成的业务键时跳过副作用。

## Task 中间件

用 `App::task_middleware(m)` 注册，在 `handle` 内调用 `next.run().await`。任务执行后中间件再报错，结果按未知处理。

## 提交与读取结果的错误

| 提交响应 | 客户端处理 |
| --- | --- |
| 503 和 `Retry-After` | 提交时队列繁忙或存储不可用，按提示等待后重发 |
| 504 `task_commit_unknown` | 按响应中的 `task_id` 查询，避免重复提交 |
| 409 `task_idempotency_conflict` | 同一键已用于不同提交内容。核对原请求，确认是另一笔业务后才换键 |
| 400 | 根据错误码修正参数或键格式 |

客户端断线重发时沿用[幂等键](../reference/HTTP.md#幂等键请求头)。要让该请求头生效，服务端还要提取 `IdempotencyKeyHeader` 并传给 `.maybe_key(..)`。查询已完成的持久任务遇到 410 `task_result_expired`，说明结果已过保留期。先核对业务记录，再决定是否重做。

## 失败钩子与任务链

任务彻底失败后，用 `NormalTask::failed` 告警或补偿。用 `.then(next)` 和 `.catch(fallback)` 安排后续任务。失败钩子和任务链都需要持久存储，见[后继与失败钩子](../../crates/runtime/docs/TASK.md#后继与失败钩子的持久化)。

## 去重与并发限制

`.key(k)` 在纯内存模式也能去重。只要记录仍在保留期内，同一进程用相同键提交同一个任务、相同内容，就能拿到相同的任务 ID。换个进程或重启后，内存里的记录无法复用。

要跨进程去重，或使用下面的 `unique`、`exclusive`、`rate` 和 `global_concurrency`，需配置[持久存储](../../crates/runtime/docs/TASK-STORAGE.md)。多个实例应共用后端和 `tasks.storage.namespace`。

| 目标 | 写法 |
| --- | --- |
| 同一请求重发时取回原任务 | 提交时加 `.key(k)`，保留期内复用 |
| 同一订单只保留一个待处理任务 | `#[task(unique = "order:{order_id}")]` |
| 同一账号的扣款串行执行 | `#[task(exclusive = "account:{account_id}")]` |
| 整个集群每分钟最多启动 60 次，同时最多运行两条 | `#[task(rate = "60/1m", global_concurrency = 2)]` |

## 死信、优先级与队列

`#[task(dead_letter)]` 保留失败记录。可把耗时任务放进单独的低优先级队列。按[扣款示例](../../examples/task-queues/README.md#死信运维)制造一次失败，修复原因后按 ID 重放。

## 发送事务邮件

用持久事件订阅发回执。发布时传入订单和用户组成的去重键，重试时保持相同的 `Message-ID`。见[邮件示例](../../examples/mailer/README.md)。

## 测试

如果接口绕过队列直接算出了词数，前面的 HTTP 检查仍会通过。开启 `testing` 后，`TestApp` 可以检查这次请求是否恰好提交了一条 `WordCount`。

在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { version = "0.0.19-alpha", features = ["testing"] }
```

新建 `src/tests.rs`。

```rust
use crate::jobs;
use kxed::prelude::*;
use kxed::testing::TestApp;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn digest_submits_one_word_count() {
    let app = App::new().routes(|router| { router.route("/digest", post(jobs::digest)); });
    let app = TestApp::start(app).await.unwrap();
    app.post_json("/digest", &kxed::serde_json::json!({ "text": "one two three" }))
        .await
        .assert_status(200);
    app.assert_submitted_times::<jobs::WordCount>(1);
    app.shutdown().await.unwrap();
}
```

运行 `cargo test` 前，`src/main.rs` 的完整内容是：

```rust
mod jobs;
#[cfg(test)]
mod tests;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().routes(|router| { router.route("/digest", post(jobs::digest)); }).run().await
}
```

测试延迟任务或重试可用 `app.clock()` 快进时间。测试 Cron 后再同步计划游标，见[停机积压与重叠](11-cron.md#停机积压与重叠)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 提交任务返回 `500` `task_internal`，错误详情提示 `need Task storage` | 在纯内存模式声明了唯一键、互斥键或任务链（`.then` / `.catch`） | 启用对应的任务存储特性，如 `task-sqlite`，并配置 `tasks.storage.url`。需要死信管理时也要使用持久化存储 |
| `.within(&txn)` 返回 `500` `task_transaction_database_mismatch` | 业务事务连接与任务存储不在同一个 SQL 库（或单测用了 `sqlite::memory:`） | 删掉单独指向别处的 `tasks.storage.url`，单测改指临时 SQLite 文件 |
| 提交返回 `400` `task_invalid_exclusive_key` 或 `task_invalid_unique_key` | `exclusive` 展开后的键为空、超过 128 字节，或混入了空格、中文等非可见 ASCII 字符。`unique` 的键只要求 1 到 256 字节 | `exclusive` 键内只拼数字或英文 ASCII ID。任意长文本先算哈希再拼入 |
| `NormalTask::run` 编译提示错误类型不可序列化 | 返回类型误写成了只供 `main` 使用的 `kxed::Result` | 将 `run` 返回类型改为 `Result<Output, AppErr>` |

继续阅读 [封闭类型和声明](../../crates/runtime/docs/TASK.md#1-封闭类型和声明)、[handle、状态和结果](../../crates/runtime/docs/TASK.md#2-taskidhandle状态和结果)、[任务队列示例](../../examples/task-queues/README.md)、[调用第三方 HTTP API](22-openapi-http-client.md#调用第三方-http-api)。
