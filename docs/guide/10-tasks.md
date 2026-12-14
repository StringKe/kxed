# 后台任务

用 `/digest` 提交分词任务，等后台返回词数。再用 `TestApp` 验证提交记录。

## 编写分词任务和接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-tasks"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/jobs.rs`，定义任务输入 `WordCount` 和提交它的 HTTP 接口。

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

`output()` 等待结果。若要立即响应，可以向调用方返回 `handle.id()`，再按 ID 查进度。

## 声明参数与改名

`#[task(name = "word-count")]` 固定存储名，`#[task(encrypted)]` 加密输入。改名时先处理[队列里的旧任务](../reference/SPEC.md#712-跨进程名字与改名)。

## 提交与结果

`ctx.submit(task).await?` 返回 `TaskHandle`。批量提交用 `ctx.submit_all(tasks)`。要轮询进度，先返回 `handle.id()`，再用 `ctx.lookup_task::<WordCount>(id).await?` 找回句柄。

| 调用 | 结果 |
| --- | --- |
| `status().await` | 立即读取当前状态 |
| `output().await` | 等待结果，失败时返回 `AppErr` |
| `outcome().await` | 区分成功、失败、取消和超时 |
| `cancel().await` | 请求取消。只丢弃句柄不会取消任务 |

## 重试与错误分类

默认失败后停止。只有确认未执行的请求才适合直接重发。若希望在结果未知时也重试，先用 `ctx.delivery_key()` 去重，再声明 `#[task(retry = "at_least_once")]`。自定义错误需实现 [CallFailure](../reference/GLOSSARY.md#失败分类)。

## 断点续跑与滚动交还

每批完成后调用 `ctx.checkpoint(&cursor).await?`。检测到 `ctx.is_draining()` 时用 `ctx.yield_for_handoff(&cursor).await` 交还任务。新实例通过 `ctx.last_checkpoint()` 读取进度。参见[重试与幂等](../../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等)。

## Task 中间件

用 `App::task_middleware(m)` 注册，在 `handle` 内调用 `next.run().await`。任务执行后中间件再报错，结果按未知处理。

## 提交与读取结果的错误

| 提交响应 | 客户端处理 |
| --- | --- |
| 503 和 `Retry-After` | 队列繁忙，按提示等待后重发 |
| 504 `task_commit_unknown` | 按响应中的 `task_id` 查询，避免重复提交 |
| 400 | 根据错误码修正参数或键格式 |

客户端断线重发时沿用[幂等键](../reference/HTTP.md#幂等键请求头)。服务端提取 `IdempotencyKeyHeader` 并传给 `.maybe_key(..)`。

## 失败钩子与任务链

任务彻底失败后，用 `NormalTask::failed` 告警或补偿。用 `.then(next)` 和 `.catch(fallback)` 安排后续任务。任务链需要持久存储，见[失败钩子](../../crates/runtime/docs/TASK.md#后继与失败钩子的持久化)。

## 去重与并发限制

下列选项依赖[持久存储](../../crates/runtime/docs/STORAGE.md)。多个实例应共用存储和 `tasks.storage.namespace`。

| 目标 | 写法 |
| --- | --- |
| 重复提交返回同一条任务 | 提交时加 `.key(k)` |
| 同一订单只保留一个待处理任务 | `#[task(unique = "order:{order_id}")]` |
| 同一账号的扣款串行执行 | `#[task(exclusive = "account:{account_id}")]` |
| 整个集群每分钟最多启动 60 次，同时最多运行两条 | `#[task(rate = "60/1m", global_concurrency = 2)]` |

## 死信、优先级与队列

`#[task(dead_letter)]` 保留失败记录。可把耗时任务放进单独的低优先级队列。按[扣款示例](../../examples/task-queues/README.md#死信运维)制造一次失败，修复原因后按 ID 重放。

## 发送事务邮件

用持久事件订阅发回执。发布时传入订单和用户组成的去重键，重试时保持相同的 `Message-ID`。见[邮件示例](../../examples/mailer/README.md)。

## 测试

开启 `testing` 特性后，`TestApp` 会记录本进程提交过的任务，方便在测试里直接断言。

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
| 提交任务返回 `500` `task_internal`（日志含 `NeedsStorage`） | 默认纯内存模式不支持唯一键、互斥键、任务链（`.then`/`.catch`）与死信 | 开启 `task-sqlite`（或 PostgreSQL / MySQL / Redis）持久化任务存储 |
| `.within(&txn)` 返回 `500` `task_transaction_database_mismatch` | 业务事务连接与任务存储不在同一个 SQL 库（或单测用了 `sqlite::memory:`） | 删掉单独指向别处的 `tasks.storage.url`，单测改指临时 SQLite 文件 |
| 提交返回 `400` `task_invalid_exclusive_key` | `exclusive` 或 `unique` 展开后的键值混入了空格、中文或空字符串 | 键内只拼数字或英文 ASCII ID，任意长文本先算哈希再拼入 |
| `NormalTask::run` 编译提示错误类型不可序列化 | 返回类型误写成了只供 `main` 使用的 `kxed::Result` | 将 `run` 返回类型改为 `Result<Output, AppErr>` |

继续阅读 [封闭类型和声明](../../crates/runtime/docs/TASK.md#1-封闭类型和声明)、[handle、状态和结果](../../crates/runtime/docs/TASK.md#2-taskidhandle状态和结果)、[任务队列示例](../../examples/task-queues/README.md)、[调用第三方 HTTP API](22-openapi-http-client.md#调用第三方-http-api)。
