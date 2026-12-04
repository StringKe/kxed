# 后台任务

把发邮件、生成报表这类耗时操作放进后台排队执行，接口不用干等，接上数据库后服务重启也不会丢。本篇用 `#[task]` 写一个统计词数的任务，由 `/digest` 接口提交并取回结果。

一条任务从提交到结束的流转如下（多实例分担执行见 [多个进程怎样组成一个集群](../MODEL.md#多个进程怎样组成一个集群)）：

```mermaid
flowchart TB
    h["接口调用 ctx.submit"] --> s["写入任务存储<br/>返回 TaskHandle"]
    s --> w["空闲工作实例领取并运行 run"]
    w -->|"成功"| ok["保存结果<br/>handle.output 读回"]
    w -->|"失败且可重试"| rt["退避等待后重新入队"]
    rt --> w
    w -->|"重试用尽"| dl["进入死信队列<br/>等待人工查看或重放"]
```

## 写代码

第 1 步：新建 `Cargo.toml`（默认在进程内存里运行任务）：

```toml
[package]
name = "guide-tasks"
version = "0.0.13-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.13-alpha"
```

第 2 步：新建 `src/jobs.rs`，定义任务输入 `WordCount` 和提交它的 HTTP 接口：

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

第 3 步：挂载路由并启动服务，写 `src/main.rs`：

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

这段代码里有三件事由框架自动处理：

- 自动注册：`#[task]` 标在 `impl NormalTask for T` 上即可编译期自动登记，不用再去 `App` 手动注册，任务结构体只需派生 `Serialize` 和 `Deserialize`。
- 默认与落盘存储：不加存储特性时任务在内存排队，进程退出即清空；生产环境开启 `task-sqlite` 等特性后自动落盘持久化。
- 分片并行计算：需要把大任务拆成多份并行跑再汇总时，可实现 `kxed::task` 下的 `MapTask` 或 `MapReduceTask`。

## 验证

先在工程目录运行 `cargo run`，再另开终端发送请求（终端约定见 [怎么读](README.md#怎么读)）：

```bash exec
# 先在工程目录运行 cargo run，另开一个终端执行（约定见教程索引的「怎么读」）
curl --fail -H 'content-type: application/json' -d '{"text":"one two three"}' http://127.0.0.1:8080/digest; echo
```

预期输出：

```text output
{"words":3}
```

`/digest` 把文本打包成 `WordCount` 任务放进后台，等 `output()` 算出词数后返回给客户端。如果不需要当场等结果，去掉 `.output().await?` 直接返回 `handle.id()` 即可。

## 在线运行

官网实时示例按章节分步统计文档字数，并提供「正常完成」「首次 503 自动重试成功」「每次都失败」三种运行模式（公开演示配额见 [官网 README](../../examples/site/README.md#公开演示的限额)）：

<!-- 不编译：由官网 examples/site 编译并在页面上方实时运行 -->
```rust,ignore demo=task/doc-stats
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Mode {
    Normal,
    /// 第一次执行在第三步失败，重试后成功。
    FailOnce,
    /// 每次执行都在第三步失败，重试用尽后任务失败。
    FailAlways,
}

#[derive(Serialize, Deserialize)]
struct CountDocs {
    mode: Mode,
}

#[derive(Clone, Serialize, Deserialize)]
struct Counted {
    docs: usize,
    chars: usize,
}

#[task]
impl NormalTask for CountDocs {
    async fn run(self, ctx: &TaskCtx) -> Result<Counted, AppErr> {
        let live = ctx.require_state::<Live>()?;
        let sections = live.library.sections();
        let total = sections.len() as u32;
        let mut counted = Counted { docs: 0, chars: 0 };
        // `attempt()` 从 0 计，页面上写「第几次执行」所以加 1。
        let attempt = ctx.attempt() + 1;
        for (index, section) in sections.iter().enumerate() {
            let done = index as u32;
            let progress = Steps {
                done,
                total,
                attempt,
            };
            live.board.step(ctx.id(), progress, Instant::now());
            let broken = match self.mode {
                Mode::Normal => false,
                Mode::FailOnce => attempt == 1,
                Mode::FailAlways => true,
            };
            if broken && done == 2 {
                // 503 是确定没执行的失败，重试策略会再来一次。
                return Err(AppErr::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "worker restarted",
                ));
            }
            let (docs, chars) = live.library.counts(section);
            counted.docs += docs;
            counted.chars += chars;
            sleep(live.step).await;
        }
        live.board.step(
            ctx.id(),
            Steps {
                done: total,
                total,
                attempt,
            },
            Instant::now(),
        );
        live.board.finish(ctx.id());
        Ok(counted)
    }
}
```

## 声明参数与改名

`#[task]` 属性参数均可省略，按需组合（完整参数表见 [封闭类型和声明](../../crates/runtime/docs/TASK.md#1-封闭类型和声明)，改名兼容见 [跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)）：

| 属性写法 | 作用 |
| --- | --- |
| `name = "WordCount", aliases = ["OldName"]` | 固定跨进程存储名，或在重构重命名结构体后平滑消费历史旧记录 |
| `queue = "reports", priority = "high"` | 将耗时任务分流到独立队列，或调整同队列内的出队优先级 |
| `retry = "at_least_once", dead_letter` | 开启最多 10 次指数退避重试，重试耗尽后保留进死信队列等人工重放 |
| `unique = "order:{id}", exclusive = "acct:{id}"` | 按结构体字段自动拼去重键防重复入队，或拼互斥键保证同账户串行 |
| `rate = "60/1m", global_concurrency = 2, slow = "5m"` | 限制全集群启动速率、总并发数，或单独放宽慢任务告警阈值 |
| `encrypted` | 用 `app.key` 自动加密落库的敏感任务参数与 `ctx.checkpoint` 进度 |

## 提交与结果

`ctx.submit(task)` 返回构建器（`TaskId`、`TaskStatus`、`RetryPolicy` 从 `kxed::task` 引入）。直接 `.await` 会立即入队，也可以链式设置执行条件：

| 链式方法 | 用途 |
|---|---|
| `.at(when)`、`.after(delay)` | 指定时刻执行，或延迟一段时间再执行 |
| `.key(k)`、`.maybe_key(opt)` | 幂等键，相同键重复提交直接拿回原任务；可选请求头传 `maybe_key` |
| `.unique(k)`、`.unique_until_started(k)`、`.unique_until_finished(k)` | 去重键，任务结束（或开始）前不重复入队，可配 `.unique_period(d)` 与 `.unique_on_conflict(UniqueConflict::Replace)` |
| `.exclusive(k)`、`.exclusive_or_queue(k)`、`.exclusive_or_skip(k)` | 互斥键，同一键同一时刻只跑一条，后来者排队或跳过 |
| `.retry(policy)` | 覆盖默认重试策略，传 `RetryPolicy::none()` 关闭重试 |
| `.timeout(d)`、`.deadline(at)` | 限制总执行时长或最晚截止时刻 |
| `.priority(p)`、`.affinity(a)`、`.cancellation(token)` | 调整优先级、节点亲和性或绑定取消令牌 |
| `.max_result(bytes)` | 收紧单次返回结果的字节上限 |
| `.within(&txn)` | 与 `db.begin_write().await?` 业务事务一起提交，写库回滚则任务也不入队（见 [期限、重试和幂等](../../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等)） |
| `.then(next)`、`.catch(fallback)` | 成功后自动接续下一任务，或失败后触发兜底任务，见 [失败钩子与任务链](#失败钩子与任务链) |

- 批量提交：`ctx.submit_all(tasks).await?` 一次最多提交 1000 条同类型任务，持久化存储下整批同成同败（见 [能力边界](../SPEC.md#11-能力边界)）。
- 允许提交的位置：HTTP、WebSocket、TCP/UDP、Task、Resident 和普通/持久事件订阅都能提交任务（Livecell 页面通过 `LivecellAppCtx::call` 提交，见 [页面动作调用 kxed 能力](../../crates/livecell/docs/LIVECELL.md#页面动作调用-kxed-能力)）；只有 `#[on(E, every_process)]` 内禁止提交。

任务函数通过 `&TaskCtx` 读取全局状态、配置或继续发事件：

```rust
#[task]
impl NormalTask for Heartbeat {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        ctx.emit(HeartbeatBeat { origin: format!("{:?}", ctx.origin()) }).await?;
        Ok(())
    }
}
```

- 状态与身份隔离：用 `ctx.require_state::<T>()?` 和 `ctx.config::<C>()?` 取依赖；后台任务不自动带 HTTP 登录态，需要校验用户或租户时把标识放进任务字段，`ctx.actor()` 仅作审计记录。

提交成功后拿到 `TaskHandle<T>`（完整状态说明见 [handle、状态和结果](../../crates/runtime/docs/TASK.md#2-taskidhandle状态和结果)）：

| 方法 | 作用 |
|---|---|
| `id()` | 返回 32 位十六进制 `TaskId`，可直接放进 JSON 或 URL 返回给前端 |
| `status().await` | 非阻塞读取当前状态（如 `queued`、`running`、`succeeded`） |
| `output().await` | 等待执行结束并取出返回值，失败则转为 `AppErr` |
| `outcome().await` | 等待结束并返回 `Result<Arc<TaskOutcome>, ResultReadError>`，用于区分取消、超时等全部结局 |
| `cancel().await` | 请求取消任务；直接丢弃 `TaskHandle` 不会取消后台任务 |

前端轮询进度时，接口先返回 `TaskId`，再由查询接口用 `lookup_task` 查状态：

```rust
async fn count_status(ctx: AppCtx, Path(id): Path<TaskId>) -> Result<Json<TaskStatus>, AppErr> {
    let handle = ctx.lookup_task::<WordCount>(id).await?;
    Ok(Json(handle.status().await?))
}
```

启用持久化存储只需要两步：

- 打开存储特性：在依赖里启用 `task-sqlite`、`task-postgres`、`task-mysql` 或 `task-redis`；纯内存模式不支持死信、唯一键、互斥键和全局限速。
- 选择存储库：优先读 `tasks.storage.url`；未配时默认共用业务 `database.url`；连业务库也没配时自动生成本地文件（记得把本地 `.sqlite*` 文件加入 `.gitignore`）。多实例部署只需指向同一个共享库与 `tasks.storage.namespace`（见 [Task 存储协议](../../crates/runtime/docs/STORAGE.md)）。

## 重试与错误分类

任务默认失败即停止（`RetryPolicy::none()`）。需要自动重试时按业务是否有外部副作用选档：

| 场景 | 写法 | 编译期要求 |
|---|---|---|
| 失败不重试 | 默认不写 | 无 |
| 只在「确定还没执行」（如 503）时重试 | 提交处写 `.retry(RetryPolicy::fixed(5, Duration::from_secs(1)))`、`exponential(..)` 或 `steps(..)` | 无 |
| 网络超时等「结果未知」也重试（最多 10 次指数退避） | 声明 `#[task(retry = "at_least_once")]` | 错误类型必须实现 `CallFailure` |
| 单次提交临时开启「结果未知也重试」 | 提交处写 `.retry(RetryPolicy::at_least_once())` 或 `.idempotent()` | 不强制检查，普通错误按结果未知重试 |
| 重试用尽后保留现场等人工处理 | 声明 `#[task(dead_letter)]` | 无 |

写重试任务时留意三条防重规则（分类细则见 [失败分类](../GLOSSARY.md#失败分类)）：

- 错误自动归类：503 属于未执行（`NotExecuted`），两档都会重试；502/504 等属于结果未知（`Indeterminate`），仅 `at_least_once` 档重试；4xx 参数错误属于确定失败（`Settled`），直接结束不重试。自定义错误加 `#[derive(CallFailure)]` 即可声明分类。
- 写库后的报错保护：已经改了数据库或调了外部接口后，后面的 `?` 改成 `.after_side_effect()?`（见 [返回错误](../HTTP.md#返回错误)），避免后续报 503 被当成「还没执行」而重复跑；调用第三方接口时把 `ctx.delivery_key()` 作为幂等键传给对方。
- 断点续跑与推迟：长任务用 `ctx.checkpoint(&offset).await?` 和 `ctx.last_checkpoint::<u64>()?` 保存进度（见 [业务检查点](../../crates/runtime/docs/TASK.md)）；外部条件未就绪时调 `ctx.snooze_for(Duration::from_secs(600))?` 并返回 `Ok`，延后重跑且不扣重试次数。

## 断点续跑与滚动交还

多实例滚动发布时，长任务用 `ctx.is_draining()`、`ctx.drain_token()` 与 `ctx.yield_for_handoff(&checkpoint).await` 在阶段边界主动交还租约，免等 30 秒租期过期：

```rust
#[task(retry = "at_least_once")]
impl NormalTask for SyncOrders {
    async fn run(self, ctx: &TaskCtx) -> Result<u64, AppErr> {
        let (mut cursor, drain) = (ctx.last_checkpoint::<u64>()?.unwrap_or(0), ctx.drain_token());
        while cursor < 100 {
            if ctx.is_draining() { return Err(ctx.yield_for_handoff(&cursor).await); }
            kxed::tokio::select! {
                _ = drain.cancelled() => return Err(ctx.yield_for_handoff(&cursor).await),
                step = process_chunk(self.batch_id, cursor) => { cursor = step?; ctx.checkpoint(&cursor).await?; }
            }
        }
        Ok(cursor)
    }
}
```

- **与业务取消 `cancel()` 分离**：`is_draining()` 与 `drain_token()` 仅在停机或管理端口 `POST /drain/tasks` 时触发；`handle.cancel().await` 仅触发 `is_cancelled()` 并结算为 `Cancelled`，不触发交还。
- **零延迟交还且不耗重试**：`yield_for_handoff(&state).await` 在当前租约保存检查点并返回 503 `task_handoff_draining`（失租返 `task_lease_lost`），调度器立即释放租约退回 `Queued`，由其他存活实例秒级续跑且不消耗业务 `attempt`（连续交还满 8 次后按 `RetryPolicy` 处置，详见 [TASK 第 4 节](../../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等)）。

## Task 中间件

要在所有任务执行前后统一打日志或做检查时，实现 `TaskMiddleware` 并用 `App::task_middleware(m)` 注册（见 [Task 中间件](../../crates/runtime/docs/TASK.md)）。中间件的 `handle(ctx, next)` 调用 `next.run().await` 执行内层逻辑；进入任务函数前报错按错误分类决定是否重试，任务函数跑完后中间件再报错则按「结果未知」处理。

## 提交与读取结果的错误

提交任务、查状态、取结果和取消时，错误都会自动转成 HTTP 响应码：

| 状态码 | 含义与客户端处理方式 |
|---|---|
| 503（带 `Retry-After`） | 队列繁忙，任务确定还没入队，等待后原样重发即可 |
| 504 `task_commit_unknown`（带 `task_id`） | 入队结果未知，按返回的 `task_id` 查询状态，不要盲目重提 |
| 4xx | 参数或键格式不合法，按错误码修正请求后再发 |
| 500 | 服务端内部错误，响应体固定为 `internal error` |

接口需要防客户端断线重发时，在请求头读取 `Option<kxed::http::extract::IdempotencyKeyHeader>` 并传给 `.maybe_key(..)`（见 [幂等键请求头](../HTTP.md#幂等键请求头) 与 [跨能力调用一览](../SPEC.md#121-跨能力调用一览)）。

## 失败钩子与任务链

任务彻底失败（重试耗尽或进死信）后要发告警或回滚业务状态，可在 `NormalTask` 里实现 `failed` 钩子：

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

多个任务按顺序串联执行，并统一捕获任意一步失败时，在提交处用 `.then` 和 `.catch` 编排：

```rust
ctx.submit(ImportOrders { batch })
    .then(RebuildReport { batch })
    .catch(NotifyOperator { batch })
    .await?;
```

- 执行保障：任务链依赖持久化存储，前一步完成与下一步入队在同一事务里原子完成；`failed` 钩子与后续任务都保证至少执行一次，调外部接口时用 `ctx.delivery_key()` 去重（取消和超时不触发 `failed`）。

## 去重与并发限制

防重复提交、同账户串行扣款和限制并发度，按场景选对应属性或方法（依赖持久化存储，合同见 [死信、优先级与队列分组](../../crates/runtime/docs/TASK.md#8-死信优先级与队列分组)）：

| 业务需求 | 写法 |
|---|---|
| 防前端连点重复提交 | 提交处加 `.key(k)`，相同幂等键直接返回同一条任务 |
| 同一订单正在处理时不再入队 | 声明 `#[task(unique = "order:{order_id}")]` 或提交处 `.unique(k)` |
| 开始执行后就允许下一条排队 | 声明加 `unique_until = "started"` 或提交处 `.unique_until_started(k)` |
| 限制去重时间窗，或用新任务顶掉未开始的旧任务 | 声明加 `unique_period = "10m"`、`unique_on_conflict = "replace"` |
| 同一账户扣款串行排队，不能并发 | 声明 `#[task(exclusive = "account:{account_id}")]` 或 `.exclusive_or_queue(k)` |
| 同一键已有任务在跑时，新来的直接跳过 | 声明加 `exclusive_policy = "skip"` 或提交处 `.exclusive_or_skip(k)` |
| 限制全集群每秒启动数或总并发数 | 声明 `rate = "60/1m"`、`global_concurrency = 2`，超限时留队等待 |
| 限制单个进程或单个队列的并发数 | 配 `tasks.concurrency` 或 `#[task(queue = "reports")]` |

花括号占位符会自动读取任务结构体里的同名字段，例如保证同一账户的扣款严格串行：

```rust
#[derive(Serialize, Deserialize)]
struct Charge { account_id: u64, cents: u64 }
#[task(exclusive = "account:{account_id}")]
impl NormalTask for Charge {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> { Ok(()) }
}
```

## 死信、优先级与队列

把耗时导出任务放进独立队列，避免堵住发验证码等实时任务：

```rust
#[task(queue = "reports")]
impl NormalTask for ExportReport {
    async fn run(self, _: &TaskCtx) -> Result<String, AppErr> { Ok(format!("{}.csv", self.name)) }
}
```

队列配置与线上运维常用操作：

- 队列并发与分流：在 `tasks` 配置里用 `[queues.reports]` 单独设并发上限，用 `[routes]` 把已有任务改派到指定队列（见 [配置参考](../CONFIGURATION.md)）；同队列内轻重缓急用 `#[task(priority = "high")]` 或 `.priority(TaskPriority::Low)` 调整。
- 暂停与调速：运行 `./app task queue pause/resume/update/list` 或在代码里调 `ctx.tasks()?.pause_queue` 等方法，一个轮询周期内在全集群生效；慢任务超过 `tasks.slow_threshold` 会打告警日志，可用 `#[task(slow = "5m")]` 单独放宽。
- 死信重放：加了 `dead_letter` 的任务彻底失败后进入死信（触发告警 `KxedTaskDeadLettered`），用 [运维命令](04-commands.md) `./app task dead list` 查看、`retry <id>` 重放、`purge <id>` 清理（见 [死信运维](../../examples/task-queues/README.md#死信运维)），也可在后台路由里调 `ctx.tasks()?.dead_letters` 分页管理（见 [在自己的路由里处理死信](../../crates/runtime/docs/TASK.md)）。

## 发送事务邮件

付款回执、密码重置这类事务邮件推荐写成 `durable` 事件订阅（也可写成 `#[task(dead_letter, retry = "at_least_once")]`，完整工程见 [mailer 示例](../../examples/mailer/README.md)）：

```rust
#[on(OrderPaid, durable)]
async fn mail_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> {
    let mailer = ctx.require_state::<Mailer>()?;
    let message_id = format!("<receipt-{}@example.com>", ctx.delivery_key().as_str());
    send_receipt(&mailer, &message_id, event.order_id, &event.email).await
}
```

- 端到端防重：发布事件时带 `.key(format!("order:{customer}:{order}"))` 避免重复入队（见 [事件](12-events.md)），发信时用 `ctx.delivery_key()` 拼 `Message-ID` 让邮局去重；SMTP 临时拒收转 503 自动重试，永久退信转 4xx 直接进死信。

## 测试

开启 `testing` 特性后，`TestApp` 会记录本进程提交过的任务，方便在测试里直接断言。

第 1 步：在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { version = "0.0.13-alpha", features = ["testing"] }
```

第 2 步：新建 `src/tests.rs`：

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

第 3 步：挂载测试模块并运行 `cargo test`（原因见 [自动化测试](18-http.md#自动化测试)），到这一步 `src/main.rs` 的完整内容是：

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

测试后台任务时常用的辅助方法（详见 [测试工具说明](../../crates/kxed/src/testing/README.md)）：

- 等待与断言：`app.drain_tasks().await` 等待队列全部跑完，`app.perform(task).await` 提交并直接拿结果；`assert_submitted::<T>`、`assert_submitted_times::<T>`、`assert_nothing_submitted` 检查提交记录（只想测入队不跑任务可设 `tasks.execution.enabled = false`）。
- 事务与快进时钟：测 `.within(&txn)` 时把测试 `database.url` 指向临时文件并用 `app.wait_until(..)` 等待入账；调 `app.clock()` 快进时间可立即触发延迟任务与重试退避，测 Cron 需再调 `app.sync_cron_clock().await`（见 [停机积压与重叠](11-cron.md#停机积压与重叠)）。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 提交任务返回 `500` `task_internal`（日志含 `NeedsStorage`） | 默认纯内存模式不支持唯一键、互斥键、任务链（`.then`/`.catch`）与死信 | 开启 `task-sqlite`（或 PostgreSQL / MySQL / Redis）持久化任务存储 |
| `.within(&txn)` 返回 `500` `task_transaction_database_mismatch` | 业务事务连接与任务存储不在同一个 SQL 库（或单测用了 `sqlite::memory:`） | 删掉单独指向别处的 `tasks.storage.url`，单测改指临时 SQLite 文件 |
| 提交返回 `400` `task_invalid_exclusive_key` | `exclusive` 或 `unique` 展开后的键值混入了空格、中文或空字符串 | 键内只拼数字或英文 ASCII ID，任意长文本先算哈希再拼入 |
| `NormalTask::run` 编译提示错误类型不可序列化 | 返回类型误写成了只供 `main` 使用的 `kxed::Result` | 将 `run` 返回类型改为 `Result<Output, AppErr>` |

## 参考

- [封闭类型和声明](../../crates/runtime/docs/TASK.md#1-封闭类型和声明) 与 [handle、状态和结果](../../crates/runtime/docs/TASK.md#2-taskidhandle状态和结果)
- [任务队列示例](../../examples/task-queues/README.md)：多队列、优先级、死信与命名定时计划
- [调用第三方 HTTP API](22-openapi-http-client.md#调用第三方-http-api)：在后台任务里调用外部接口
