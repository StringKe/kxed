# 后台任务

本篇用 `#[task]` 声明一个统计词数的 Task，HTTP handler 提交它并等结果。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-tasks"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/jobs.rs`：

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

`src/main.rs`：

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

Task 是 kxed 唯一的后台工作模型，立即、定时、延时、周期执行和分布式计算都走它。`#[task]` 写在 `impl NormalTask for T` 上，输出与错误类型取自 `run` 的签名；输入 struct 自己写 serde derive。

声明即注册：`#[task]` 把声明登记进 inventory，启动时统一注册，`App` 上没有 Task 注册调用。Map 与 MapReduce 分别写在 `impl MapTask` 与 `impl MapReduceTask` 上，类型在 `kxed::task`。

Task 存储的位置按这个顺序取：写了 `tasks.storage.url` 就用它；没写而应用用 SeaORM 且 `database.url` 指向 SQL 库（内存 SQLite 除外）时用业务库，`.within(&txn)` 因此不用把同一个 URL 写两遍；都没有时，加入第一个 Task 声明后 `cargo run` 在工作目录生成 Task 存储文件 `kxed-tasks.sqlite` 及其 `-wal`、`-shm` 文件，把 `kxed-tasks.sqlite*` 加进 `.gitignore`。没有 Task 声明与 durable 订阅者时，Task 存储是缺省文件或沿用的业务库都不打开，不在业务库里建 Task 表。

沿用 SQLite 业务库而写入密集、又不需要 `.within` 时，用 `tasks.storage.url` 把 Task 存储分到独立文件，两边不再争同一个写锁。Task 存储沿用 SQLite 业务库时，先读后写的业务事务用 `db.begin_write().await?` 开，deferred 的 `begin()` 在升级写锁时可能返回 503 `task_storage_unavailable`，见 [排查](troubleshooting.md)。

提交成功表示存储已确认接纳，不表示 handler 已完成。多个实例共享工作队列时配置相同的 `tasks.storage.url` 与 `tasks.storage.namespace`，重启后未完成的任务与计划游标都能恢复，见 [Task 存储协议](../../capabilities/task/STORAGE.md)。

## 验证

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"one two three"}' http://127.0.0.1:8080/digest; echo
```

预期输出：

```text output
{"words":3}
```

## 声明参数与改名

`#[task]` 的参数（`name`、`aliases`、`dead_letter`、`encrypted`、`priority`、`queue`、`retry`、`exclusive`、`exclusive_policy`、`unique`、`unique_until`、`rate`、`global_concurrency`、`slow`、上限）全部可以省略，取值与缺省见 [SPEC 的封闭类型和声明](../SPEC.md#71-封闭类型和声明)。输入与结果上限缺省取协议上限，只在要收紧时才写。输入里有手机号、证件号这类敏感字段时写 `#[task(encrypted)]`，输入与 `ctx.checkpoint` 的进度在存储里只留 `app.key` 加密的密文，要先配置 `app.key`。

持久记录按声明的 `name` 找回 handler，缺省是类型名。改已上线 Task 的类型名时写 `#[task(name = "WordCount")]` 固定旧名；也可以保留新名，把旧名写进 `aliases`。规则与预检报告见 [SPEC 的跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)。

## 提交与结果

这一节与下一节的片段用到的 `TaskId`、`TaskStatus` 与 `RetryPolicy` 不在 prelude 里，用到的文件开头另写 `use kxed::task::{RetryPolicy, TaskId, TaskStatus};` 与 `use std::time::Duration;`。

`ctx.submit(task)` 返回一个 builder，直接 `.await` 就是立即提交，需要时先链式设置：

| 写法 | 作用 |
|---|---|
| `.at(when)`、`.after(delay)` | 在绝对时刻或一段延时后执行 |
| `.key(k)`、`.maybe_key(option)` | 幂等键：同键重提拿回同一个 Task，客户端会重发请求时才需要；键来自可选的请求头时用 `maybe_key`，`None` 等于不设键 |
| `.unique(k)`、`.unique_until_started(k)`、`.unique_until_finished(k)` | 唯一键：同一个 Task 同键的那一条结束前（`unique_until_started` 是开始执行前）再提交拿回它、不重复入队。`.unique(k)` 只换声明里的 `unique` 键，阶段沿用 `unique_until`；另两个换键并固定阶段，不看声明，见下文[去重与并发限制](#去重与并发限制) |
| `.exclusive(k)`、`.exclusive_or_skip(k)`、`.exclusive_or_queue(k)` | 互斥键：同键同一时刻只执行一条，后来者按处置排队（`Queue`）或在轮到执行时以 `Cancelled` 结束（`Skip`）。`.exclusive(k)` 只换声明里的 `exclusive` 键，处置沿用 `exclusive_policy`，读调用点时要看声明；另两个换键并固定为 `Skip` 与 `Queue`，不看声明 |
| `.retry(policy)` | 覆盖声明的重试策略，`RetryPolicy::none()` 关闭重试 |
| `.timeout(d)`、`.deadline(at)` | 总执行时限，两者二选一 |
| `.priority(p)`、`.affinity(a)`、`.cancellation(token)` | 本次提交的优先级、放置亲和与取消令牌 |
| `.max_result(bytes)` | 把这次的结果上限收得比声明更紧 |
| `.within(&txn)` | 在调用方的 sea-orm 事务里接纳，事务回滚则 Task 不存在。事务用 `db.begin_write().await?` 开，要求 Task 存储在事务所在库上，只写 `database.url` 时缺省就是；报错的原因与改法见[排查](troubleshooting.md)与 [SPEC 第 7.4 节](../SPEC.md#74-deadlineretry-和幂等) |
| `.then(next)`、`.catch(fallback)` | 成功后接着提交 `next`，链上任一条失败时提交 `fallback`，见下文[失败钩子与任务链](#失败钩子与任务链) |

例如 `ctx.submit(task).after(Duration::from_secs(5)).key(order_key).await?`。键的合法性在 `.await` 时判定，非法时返回 400 `task_invalid_idempotency_key`。同一类型的一批 Task 用 `ctx.submit_all(tasks).await?` 一次立即提交，至多 1000 条，返回同序的 handle，持久存储下全成或全不成，合同见 [SPEC 的能力边界](../SPEC.md#11-能力边界)。

任何上下文都能提交：HTTP、WebSocket、业务 TCP 与 UDP、Task、Resident 与 Event 订阅里写法相同。唯一的例外是 `#[on(E, every_process)]` 订阅，它在每个进程各执行一次，在里面提交返回 500 `task_origin_forbidden`，见 [Event 订阅](07-events.md)。

Livecell 页面动作没有 `AppCtx`，先经 `LivecellPlugin::app_ctx()` 取得的 `LivecellAppCtx` 拿到它，调用写 `self.app.call(|app| async move { app.submit(task).await }).await?`：在页面 `event` 里 `?` 成 `LiveError`，在 Fly Resource service 里 `?` 成 `ResourceError`，见 [页面动作调用 kxed 能力](../LIVECELL.md#页面动作调用-kxed-能力)。

Task 上下文按引用传给 handler，例如在 Task 里发布一个 Event：

```rust
#[task]
impl NormalTask for Heartbeat {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        ctx.emit(HeartbeatBeat { origin: format!("{:?}", ctx.origin()) }).await?;
        Ok(())
    }
}
```

Task handler 用 `ctx.require_state::<T>()?` 与 `ctx.config::<C>()?` 读依赖，与 HTTP handler 写法相同，依赖来自实际执行的进程。Task 不继承 HTTP 身份，租户、账户等业务标识放进任务输入，执行时按输入重新校验。随任务传递的只有审计操作者（`TaskCtx::actor()`）：它取提交者，只用于记录谁发起了写入，不是授权身份。

`.await` 得到 `TaskHandle<T>`：

| 方法 | 作用 |
|---|---|
| `id()` | 不透明的 `TaskId`，直接放进 JSON 响应，在 JSON 与 URL 里是 32 位十六进制字符串 |
| `status().await` | 当前状态的快照，不阻塞 |
| `output().await` | 等到终态，成功时返回 `run` 的输出，其余结局是 `TaskOutputError`，handler 里直接 `?`；本进程仍缓存这个结果时每次调用复制一份，结果大又要多次读取时保存第一次取到的值 |
| `outcome().await` | 等到终态，返回 `Result<Arc<TaskOutcome>, ResultReadError>`，`Ok` 里是完整的 `TaskOutcome`，需要区分每种结局时用 |
| `cancel().await` | 请求取消；drop 一个 handle 不取消 Task |

`output()` 的业务错误原样转回 `AppErr`，取消、截止与丢失各有固定的状态码与 code，见 [SPEC 第 7.2 节](../SPEC.md#72-taskidhandle状态和结果)。`TaskStatus` 的非终态是 `Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing`，终态是 `Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost`、`Dead`。它序列化与 `Display` 都是 snake_case，可以直接放进 JSON 响应。

要让 HTTP 请求立即返回、调用方稍后再查时，返回 `handle.id()`，查询的路由直接用 `Path<TaskId>` 取 id，再用 `ctx.lookup_task::<WordCount>(id).await?` 取回 handle：

```rust
async fn count_status(ctx: AppCtx, Path(id): Path<TaskId>) -> Result<Json<TaskStatus>, AppErr> {
    let handle = ctx.lookup_task::<WordCount>(id).await?;
    Ok(Json(handle.status().await?))
}
```

`TaskId` 在 `Json`、`Path` 与 `Query` 里都按字符串进出，路径里的 id 格式不对时提取器返回 400 `invalid_path`；不存在或类型不符返回 404。手里是 id 文本时 `lookup_task` 同样收 `&str`，格式不对返回 400 `task_invalid_id`。

## 重试与错误分类

什么都不写时不重试（`RetryPolicy::none()`），失败一次就结束。要重试时从两档里选一档：

| 想要 | 写法 | 错误类型的检查 |
|---|---|---|
| 失败就结束 | 什么都不写 | 无 |
| 普通档：只重试确定没执行的失败，自定次数与间隔 | `.retry(RetryPolicy::fixed(5, Duration::from_secs(1)))`、`RetryPolicy::exponential(..)`，或逐次指定等待的 `RetryPolicy::steps(5, &[Duration::from_secs(1), Duration::from_secs(30)])`（表用完后一直取最后一项） | 无 |
| idempotent 档：结果未知的失败也重试，共执行至多 10 次，第 n 次重试前等 500ms × 2^(n-1)（0.5s、1s 直到 128s），另加至多 25% 抖动 | 声明 `#[task(retry = "at_least_once")]` | 编译期要求错误类型实现 `CallFailure` |
| 同上，只在某次提交时用，或自定次数与间隔 | 提交点 `.retry(RetryPolicy::at_least_once())`，或在普通档的策略上接 `.idempotent()` | 不检查，没有实现 `CallFailure` 的错误全部按结果未知重试 |
| 重试用尽后进死信，留给人工处理 | 声明 `#[task(dead_letter)]`；只写 `.idempotent()` 时用尽后以 Failed 结束，死信里查不到 | 无 |

是否重试只看失败的分类：确定没执行（`NotExecuted`）的失败两档都重试，结果未知（`Indeterminate`）的失败只有 idempotent 档重试，结局已定（`Settled`）的失败都不重试。

handler 返回的业务错误按它的 `class()` 分类。缺省的 `AppErr` 按状态码分类：503 是确定没执行，4xx 是结局已定，其余 5xx 是结果未知；`AppErr::wiring` 与 `AppErr::invariant` 的 500 记下了结局已定。自定义错误枚举写 `#[derive(CallFailure)]` 逐个变体声明分类，没有实现 `CallFailure` 的错误类型按结果未知处理。提交点写法下 `String` 这类错误在 idempotent 档全部按结果未知重试，参数校验失败也会重试到用尽，所以先给错误类型加 `#[derive(CallFailure)]` 或改用 `AppErr`。

选了普通档或 idempotent 档时，重试的依据是 handler 返回的错误分类，不是 handler 有没有运行过。run 里先写库、再用 `?` 转出 `ctx.emit(..).await` 满载的 `Reject::Busy` 这类框架错误时，它是 503 `NotExecuted`，两档都会把整个 handler 重跑一遍。提交副作用之后的 `?` 写 `.after_side_effect()?`，把这类错误改成结果未知，写法见 [返回错误](02-http.md#返回错误)。

错误类型是 `#[derive(CallFailure)]` 枚举时写法相同：给它加一个 `#[call_failure(code = "charge_interrupted", class = indeterminate, after_side_effect)]` 单元变体（如 `Interrupted`），副作用之后同样写 `.after_side_effect()?`，错误落到这个变体，结局是结果未知。要保留原错误时变体写成 `Interrupted(SideEffectFailure)`，它随 Task 结果一起序列化。

声明 `retry = "at_least_once"` 的 Task 要求错误类型实现 `CallFailure`，否则编译失败，首行是 `` `String` does not implement `CallFailure`, so its failure class is unknown ``（`String` 换成你的错误类型），`required by a bound` 一行指向 `RetryNeedsCallFailure`；Map 与 MapReduce 被重试的是 child，这一行是 `RetryNeedsChildCallFailure`，首行里是 child 的错误类型。分类名字的完整对照见 [术语表的失败分类](../GLOSSARY.md#失败分类)。

idempotent 档会让 handler 对外部系统的副作用可能执行多次。用 `ctx.delivery_key()` 去重：同一条记录的每次 attempt 拿到同一个键，提交带了 `.key(..)` 时就是它。

处理大批数据时每做完一段写 `ctx.checkpoint(&offset).await?`，重试或换进程接管后 `ctx.last_checkpoint::<u64>()?` 读回最后一次写下的进度，从那里继续，写法见 [kxed-task 的业务检查点](../../capabilities/task/README.md#业务检查点)。外部条件还不满足（上游还没出账单）时写 `ctx.snooze_for(Duration::from_secs(600))?` 再返回 `Ok`：这次不结算，10 分钟后以同一 attempt 再跑，不计重试，至多推迟 30 天。N>1 下 Task 被转发到另一个进程执行（带 `.affinity(..)`，或显式内存模式按负载转发）时两者照样可用，进度送回持有这次执行的进程写入。

## Task 中间件

所有 Task 在 `run` 前后都做的事（检查依赖可用、打统一日志）写成一个 `TaskMiddleware`，用 `App::task_middleware(m)` 登记，每次 attempt 都经过它，先登记的包在外层；`handle(ctx, next)` 里 `next.run().await` 执行内层中间件与 handler，代码见 [kxed-task 的 Task 中间件](../../capabilities/task/README.md#task-中间件)。中间件返回 `Err` 时这次 attempt 失败，按上一节的分类重试，例如 503 是确定没执行，handler 这次不运行；handler 跑完后再返回 `Err` 按结果未知计。只有部分 Task 需要的逻辑仍写成普通函数在各自 `run` 里调用。

## 提交与读取结果的错误

提交、`status()`、`output()`、`cancel()` 与 `lookup_task` 的错误都转成 `AppErr`，handler 直接 `?`。客户端按状态码处理：

| 状态码 | 客户端该怎么做 |
|---|---|
| 503，带 `Retry-After` | 确定没有写入或执行，退避后重试 |
| 504 `task_commit_unknown`，响应带 `task_id` | 提交可能已被接纳，按 `task_id` 查询，不要直接重提交 |
| 4xx | 请求本身有问题或冲突，按 code 修正后再提交 |
| 500 | 内部错误，响应体固定为 `internal error` |

客户端要能安全重发提交时，从请求里取一个稳定的幂等键放进 `.key(..)`；键来自 `Idempotency-Key` 请求头时 handler 参数写 `Option<kxed::http::extract::IdempotencyKeyHeader>` 交给 `.maybe_key(..)`，见 [幂等键请求头](02-http.md#幂等键请求头)。全部 code 见 [SPEC 的跨能力调用一览](../SPEC.md#121-跨能力调用一览)。

## 失败钩子与任务链

Task 最终失败时要通知运维或回滚业务状态，在 impl 块里写 `failed`：

```rust
#[task]
impl NormalTask for ImportOrders {
    async fn run(self, _: &TaskCtx) -> Result<u64, AppErr> {
        import_orders(self.batch).await
    }

    async fn failed(self, _: &TaskCtx, failure: TaskFailure<AppErr>) {
        kxed::tracing::warn!(batch = self.batch, %failure, "order import failed");
    }
}
```

`failed` 在这条 Task 结算为 `Failed` 或进入死信后至少运行一次，参数是原来的 Task 值和最终的失败；取消、超过期限与丢失不触发。执行到一半的进程崩溃时钩子会再跑一次，所以发告警、回滚这类外部副作用要幂等，用 `ctx.delivery_key()` 去重。钩子自己失败时不重试，也不再触发钩子。A 成功后再跑 B、任一步失败时报警，在提交处串起来：

```rust
ctx.submit(ImportOrders { batch })
    .then(RebuildReport { batch })
    .catch(NotifyOperator { batch })
    .await?;
```

多次 `.then` 依次执行，前一条失败时后面的不再提交，`.catch` 接住链上任一条的失败。Map 与 MapReduce 也能这样写，`.then` 就是整批子任务完成后的回调，进度用 `handle.progress().await?` 读。后继与前一条的终态在同一次存储写入里落库，进程崩溃不会丢，也不会多出一条。后继本身按至少一次执行，外部副作用用 `ctx.delivery_key()` 去重。钩子与任务链都需要持久 Task 存储。

## 去重与并发限制

去重有三种写法，并发限制按范围从本进程到全集群。按要做的事选：

| 要做的事 | 写法 | Laravel 对应 |
|---|---|---|
| 客户端重发同一个请求时不重复提交 | `.key(k)` 幂等键，同键同内容拿回同一个 Task | 无内置对应 |
| 同一件事只保留一条待执行，结束前再提交拿回它 | 声明 `#[task(unique = "order:{order_id}")]` 或提交处 `.unique(k)` | `ShouldBeUnique` |
| 同上，但开始执行后就允许再排一条 | 声明再加 `unique_until = "started"`，或提交处 `.unique_until_started(k)` | `ShouldBeUniqueUntilProcessing` |
| 同键不并发执行，后到的排队 | 声明 `#[task(exclusive = "account:{account_id}")]`，或提交处 `.exclusive(k)`（处置沿用声明的 `exclusive_policy`，没声明时排队）或 `.exclusive_or_queue(k)` | `WithoutOverlapping` |
| 同键不并发执行，后到的直接丢掉 | 声明再加 `exclusive_policy = "skip"`，或提交处 `.exclusive_or_skip(k)` | `WithoutOverlapping` 加 `dontRelease()` |
| 全部进程合计限速、限同时执行数 | 声明 `rate = "60/1m"`、`global_concurrency = 2` | `RateLimited`、`Redis::funnel` |
| 本进程一类 Task 的并发 | `#[task(queue = "reports")]` 加 `tasks.queues.<name>.concurrency`，运行中用 `./app task queue update <queue> --concurrency <n>` 或 `set_queue_concurrency` 改 | 队列 worker 数 |
| 本进程全部 Task 的并发 | `tasks.concurrency` | worker 进程数 |

同一个账户的扣款不能并行时，给 Task 声明互斥键，模板里的 `{account_id}` 取 Task 自己的字段：

```rust
#[derive(Serialize, Deserialize)]
struct Charge { account_id: u64, cents: u64 }
#[task(exclusive = "account:{account_id}")]
impl NormalTask for Charge {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}
```

同键的 Task 在所有进程上同一时刻只执行一条，后到的排队等前一条结束；声明 `exclusive_policy = "skip"` 或用 `.exclusive_or_skip(k)` 提交的那一条在轮到执行时以 `Cancelled` 结束，handler 不运行；声明了 `exclusive_policy = "skip"` 或 `unique_until = "started"` 的 Task 在个别提交点要排队或挡到结束时，写 `.exclusive_or_queue(k)` 或 `.unique_until_finished(k)`，不必再拆一个 Task。Map 与 MapReduce 的 root 直到整张图结束都占着互斥键，子任务不继承它。

调第三方接口的 Task 写 `rate = "60/1m"` 与 `global_concurrency = 2` 时，全部进程合计每分钟至多开始 60 条、同时至多 2 条，超限的留在队列里，不计重试。几项限制同时写时各自生效，取最紧的一个。唯一键、互斥键与两项全局限额都需要持久 Task 存储，合同见 [SPEC 第 7.11 节](../SPEC.md#711-死信优先级与队列分组)。

## 死信、优先级与队列

失败后要人工处理的 Task 声明 `dead_letter`，重试用尽或不可重试的失败让它进入 `Dead`，按 `tasks.dead_letter_retention` 保留。日常处理用 binary 自带的[运维命令](09-commands.md)：`./app task dead list` 列出死信与失败原因，`./app task dead retry <id>` 重放一条，`./app task dead retry --all --name <task>` 重放一个声明的死信，`./app task dead purge <id>` 清理（终端上要确认，脚本里带 `--force`）。

全量重放用 `--all`，不在 HTTP 路由里循环：它在命令进程里执行，不受 `server.http.handler_timeout`（默认 30s）约束；一次至多 10000 条，没处理完时结果带 `next`，用 `--all --after <next>` 续接，以 0 退出不代表全部重放完，见[内建命令表](09-commands.md#内建命令)。有记录进入死信时告警 `KxedTaskDeadLettered` 报出，内建命令的完整流程见 [task-queues 示例](../../examples/task-queues/README.md#死信运维)。

要在自己的路由里分页查看、重放或清理死信时，入口是 `ctx.tasks()?` 返回的 `kxed::task::TaskService` 上的 `dead_letters`、`requeue_dead_letters`、`requeue_dead` 与 `purge_dead`，每次请求处理一页；handler 写法、翻页游标与中途出错时的结果见 [kxed-task 的在自己的路由里处理死信](../../capabilities/task/README.md#在自己的路由里处理死信)，自己写命令见[运维命令](09-commands.md#写一条命令)。

优先级用 `#[task(priority = "high")]` 声明，单次提交用 `.priority(kxed::task::TaskPriority::Low)` 覆盖。同一队列内先执行高优先级，持续的高优先级流量会让低优先级一直等待，需要隔离时用队列。

队列把一类 Task 的并发与其他 Task 隔开，只写声明就能运行：

```rust
#[task(queue = "reports")]
impl NormalTask for ExportReport {
    async fn run(self, _: &TaskCtx) -> Result<String, AppErr> {
        Ok(format!("{}.csv", self.name))
    }
}
```

声明过的队列自动存在，并发取 `tasks.queues.default_concurrency`。要单独限制某个队列时在 `config/tasks.toml` 写 `[queues.reports]` 与 `concurrency = 2`。配置了却没有任何声明的队列名会让启动失败，用来拦住拼写错误，键的写法见[配置参考](../CONFIGURATION.md)。不改代码把一个 Task 挪到 `default` 或另一个已声明的队列时，在同一文件写 `[routes]` 与 `ExportReport = "default"`，名字对不上声明同样启动失败。

队列可以在运行中暂停与调整并发：`./app task queue pause reports --for 10m` 暂停 reports 队列十分钟，`./app task queue resume reports` 提前恢复，`./app task queue update reports --concurrency 2` 把每个进程上的并发改成 2，`--reset-concurrency` 撤销，`./app task queue list` 查看状态。两种控制都在一个轮询间隔内对共用 Task 存储的全部进程生效，正在执行的照常完成。

代码里写 `ctx.tasks()?.pause_queue("reports").await?`、`pause_queue_for`（对应 `--for`）、`resume_queue`、`set_queue_concurrency("reports", Some(2))`（`None` 对应 `--reset-concurrency`）。互斥键与全局限额见上一节[去重与并发限制](#去重与并发限制)。

声明了重试却没写 `dead_letter` 的 Task，最后一次失败只在 `tasks.results.ttl` 内可查；重试策略不是 `idempotent()` 档的，结局不明的失败不再重试。这两种声明在 `config check` 与启动时各写一条 warn 列出名字。运行中变慢的 Task 用 `tasks.slow_threshold` 找出：单次 attempt 超过它就写一条 WARN；本来就慢的声明写 `#[task(slow = "5m")]` 单独放宽，`slow = "0s"` 关闭，见[配置参考](../CONFIGURATION.md)。

## 发送事务邮件

框架不带邮件客户端，回执类邮件由应用用成熟的 SMTP 库（例如 lettre）发送。发信首选写在 durable 订阅里：它本身是一条持久 Task，按 `at_least_once` 策略重试，用尽或不可重试时进死信。

```rust
#[on(OrderPaid, durable)]
async fn mail_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> {
    let mailer = ctx.require_state::<Mailer>()?;
    let message_id = format!("<receipt-{}@example.com>", ctx.delivery_key().as_str());
    send_receipt(&mailer, &message_id, event.order_id, &event.email).await
}
```

发布方写 `ctx.emit(OrderPaid { .. }).key(format!("order:{customer}:{order}")).await?`，带键后同一用户对同一订单的重发不会多投递 durable 订阅者（缺省与 `every_process` 订阅者每次都会执行），订阅与发布的规则见 [Event 订阅](07-events.md)。

`send_receipt` 把 SMTP 结果转成对应分类的 `AppErr`：4xx 回复是确定没收下，返回 503；连接中断时邮件可能已被收下，返回 502；地址非法或永久拒收返回 4xx，直接进死信。`Message-ID` 取自投递键，收件端能识别重试造成的重复。

同样的结局也能写成 Normal Task：声明 `#[task(dead_letter, retry = "at_least_once")]`，`run` 调用同一个 `send_receipt`，提交点不需要额外参数。完整代码与四种 SMTP 结局的测试在 [mailer 示例](../../examples/mailer/README.md)。

## 调用第三方 HTTP API

Task 与 durable 订阅里同样用 `ctx.http()?` 调第三方 API，每次尝试受 Task 期限（提交时的 `.deadline(..)` 或 `.timeout(..)`）的剩余时间约束，失败分类与本篇 [重试与错误分类](#重试与错误分类) 一致。写法见 [JSON API 的调用第三方 HTTP API](19-api.md#调用第三方-http-api)。

## 测试

`kxed::testing::TestApp` 记下本进程准入成功的 Task 提交，`submissions::<T>()` 按提交顺序取出某个 Task 类型的提交，测试据此断言 handler 提交了什么。`TestApp` 在 kxed 的 `testing` feature 里，只给测试打开。

在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
```

新建 `src/tests.rs`：

```rust
use crate::jobs;
use kxed::prelude::*;
use kxed::testing::TestApp;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn digest_submits_one_word_count() {
    let app = App::new().routes(|router| {
        router.route("/digest", post(jobs::digest));
    });
    let app = TestApp::start(app).await.unwrap();
    app.post_json("/digest", &kxed::serde_json::json!({ "text": "one two three" }))
        .await
        .assert_status(200);
    app.assert_submitted_times::<jobs::WordCount>(1);
    app.shutdown().await.unwrap();
}
```

`src/main.rs` 挂上测试模块，到这一步 `src/main.rs` 的完整内容是：

```rust
mod jobs;
#[cfg(test)]
mod tests;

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

然后运行 `cargo test`。测试写在 binary 自己的模块里，不放进 `tests/` 目录，原因见 [HTTP 的自动化测试](02-http.md#自动化测试)。

Task 照常执行。只想断言提交、不想执行 handler 时，在 `kxed::testing::config()` 上覆盖 `tasks.execution.enabled = false` 再交给 `App::config`。被拒的提交（例如输入超过 `max_input`）不在记录里，`TestCluster` 子进程里的提交也不在。`.within(&txn)` 的提交在事务提交、本进程领取执行时才出现在记录里，按领取顺序排在其他提交之后，带 `.after(..)` 或 `.at(..)` 的要到期领取后才出现；事务回滚则不出现，与 Task 本身的去留一致；覆盖了 `tasks.execution.enabled = false` 时它也不出现。

测试配置只覆盖 `database.url` 时 Task 存储沿用这个业务库，与部署同一规则，`.within(&txn)` 不用再写 `tasks.storage.url`；`database.url` 是 `sqlite::memory:` 时不沿用（每个连接池各是一个库，`.within` 返回 500 `task_transaction_database_mismatch`），要测 `.within` 就把业务库指向临时文件。两者都没写时 Task 存储是内存 SQLite。

`.within` 的提交异步进入记录，断言前写 `app.wait_until("the word count is admitted", |app| app.submissions::<jobs::WordCount>().len() == 1).await;`，上限是 `EVENT_LIMIT`。

`submissions::<T>()` 的每条是 `Submission<T>`，字段为 `input`（解回的输入）、`priority`、`run_at`、`key`、`deadline`、`exclusive`、`unique`。`unique` 是 `Unique`，`exclusive` 是 `Exclusive`，都在 `kxed::task`，都有 `key()`，`policy()` 分别返回 `UniquePolicy` 与 `ExclusivePolicy`，例如 `submission.unique.as_ref().map(Unique::key) == Some("order:7")`。

`assert_submitted::<T>(|submission| ..)` 要求至少一条满足条件，`assert_submitted_times::<T>(n)` 核对次数，`assert_nothing_submitted()` 要求什么都没提交。断言失败时按 JSON 列出实际记录。

`app.tasks()?` 与 `ctx.tasks()?` 同一个方法：`let id = app.tasks()?.trigger_cron(schedule.id()).await?;` 立即触发计划，再用 `app.app().lookup_task::<T>(id).await?.output().await?` 等结果。`app.drain_tasks().await` 等积压里排队与执行中的 Task 跑完，上限 `EVENT_LIMIT`，不等未到期的延迟提交与 Cron；`app.perform(task).await` 提交一个 Task 并返回结局。

`app.clock()` 的 `TestClock` 不改变 Task 与 Cron 的执行时刻：到期由 Task 存储按自己的时钟判断（SQLite 是 SQL 里的 `unixepoch`，PostgreSQL 与 MySQL 是数据库服务器时间），前移时钟后延迟提交不会提前执行，Cron 也不会补出 occurrence。框架不让存储跟随 `TestClock`：到期、租约与保留期在同一个存储时钟上判断，跟随前移会让执行中记录的租约一起过期、被重新领取，测试结果与部署不同。

要测定时清理这类 Cron，用 `trigger_cron` 立即触发；要测延迟 Task 做了什么，用 `app.perform(task)` 直接执行，执行时刻断言 `submissions::<T>()` 的 `run_at`，它按应用时间记录，冻结并前移一天后，handler 用 `ctx.now()` 算出的 `.at(..)` 与 `.after(..)` 都从前移后的时刻起算。

## 参考

- [SPEC 的封闭类型和声明](../SPEC.md#71-封闭类型和声明)：`#[task]` 参数与上限
- [SPEC 第 7.2 节](../SPEC.md#72-taskidhandle状态和结果)：handle、状态与结果
- [Task 存储协议](../../capabilities/task/STORAGE.md)
- [task-queues 示例](../../examples/task-queues/README.md)：优先级、队列、死信与命名 Cron
- [mailer 示例](../../examples/mailer/README.md)：事务邮件
