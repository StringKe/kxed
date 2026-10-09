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

#[task(output = u32, max_input = 4096, max_result = 256)]
pub(crate) struct WordCount {
    text: String,
}

impl NormalTask for WordCount {
    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> {
        u32::try_from(self.text.split_whitespace().count())
            .map_err(|_| AppErr::internal("text has too many words"))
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
    let handle = ctx
        .submit(WordCount { text: request.text }, TaskOptions::default())
        .await?;
    let outcome = handle.result().await?;
    match outcome.as_ref() {
        TaskOutcome::Succeeded(words) => Ok(Json(DigestResponse { words: *words })),
        other => Err(AppErr::internal(format!(
            "word count did not succeed: {:?}",
            other.status()
        ))),
    }
}
```

`src/main.rs`：

```rust
mod jobs;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/digest", post(jobs::digest));
        })
        .run()
        .await
}
```

Task 是 kxed 唯一的后台工作模型：立即执行、定时执行、延时执行、周期执行和分布式计算都走它。声明用 `#[task]`，落在一个非泛型 struct 上。全部参数都可以省略，最简写法是 `#[task] struct SendEmail { .. }`，它是一个输出 `()`、错误为 `AppErr` 的 normal Task。

**声明即注册**。`#[task]` 生成 `TaskSpec` 实现，并把一条 `TaskDeclaration` 提交进 inventory；`TaskPlugin` 启动时把 inventory 里的全部声明注册进 `TaskService`。`App` 上没有、也不需要 Task 注册调用。

加入第一个 Task 声明之后，`cargo run` 会在工作目录生成默认的 Task 存储文件 `kxed-tasks.sqlite` 及其 `-wal`、`-shm` 文件，把 `kxed-tasks.sqlite*` 加进 `.gitignore`。没有任何 Task 声明的应用不打开 Task 存储。

本例使用默认持久 assembly，提交成功表示数据库已确认接纳，不表示 handler 已完成。通过 `tasks.storage.url` 和 `tasks.storage.namespace` 指定数据源，共享工作队列的实例使用相同配置；默认使用进程工作目录中的 SQLite 文件，不按进程数量切换后端。

Normal、Map、MapReduce、延时和 Cron 使用同一套 API，重启可恢复未完成任务、图状态与计划游标，见 [Task 存储协议](../../capabilities/task/STORAGE.md)。业务副作用仍需稳定业务键保证幂等。

## 验证

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"one two three"}' http://127.0.0.1:8080/digest; echo
```

预期输出：

```text output
{"words":3}
```

## 声明参数与改名

`#[task]` 的参数（`mode`、`error`、`output`、`child`、上限、`identity`、`aliases`、`dead_letter`、`priority`、`queue`、`retry`）与缺省值见 [SPEC 的封闭类型和声明](../SPEC.md#71-封闭类型和声明)。`#[task]` 自动补 serde derive，不需要手写 `#[derive(Serialize, Deserialize)]`。

持久记录按声明的 `identity` 找回 handler。改已上线 Task 的类型名或 crate 名时按三步走：先写 `identity = ".."` 固定持久身份，再把预检报告里旧的名字写进 `aliases`，上线后用 `requeue_dead` 重放改名期间进了死信的记录。缺省值、匹配顺序与各类声明的对照见 [SPEC 的跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)。

## 提交方式与结果

提交从任何上下文发起，入口是 prelude 匿名引入的扩展 trait `AppCtxTasks`（方法直接可用，具名路径 `kxed::AppCtxTasks`）：

| 方法 | 触发 | 返回 |
|---|---|---|
| `ctx.submit(task, options)` | 立即 | `Result<TaskHandle<T>, TaskSubmitError>` |
| `ctx.submit_at(task, when, options)` | 绝对时间 `SystemTime` | 同上 |
| `ctx.submit_after(task, delay, options)` | 相对延时 `Duration`，`Duration::ZERO` 是错误 | 同上 |
| `ctx.schedule_cron(task, schedule, options)` | 周期 | `Result<CronHandle<T>, CronScheduleError>` |
| `ctx.submit_in(&conn, task, trigger, options)` | 在调用方的 sea-orm 连接或事务里接纳；经 facade `kxed` 使用时总可用，直接依赖 `kxed-task` 时要开任一 SQL 存储 feature（`storage-sqlite`、`storage-postgres` 或 `storage-mysql`） | 同 `submit` |

`use kxed::prelude::*` 之后，`AppCtx`、`Ws`、`Tcp`、`Udp`、`ResidentCtx` 与 Task 的三种上下文 `TaskCtx`、`MapCtx`、`ReduceCtx` 都能直接调用 `submit`、`submit_at`、`submit_after`、`schedule_cron`、`emit`、`resident`、`push` 与 `broadcast`。

例外是缺省的每进程订阅 `#[on(E)]`：在它里面调用 `submit`、`submit_at`、`submit_after` 与 `schedule_cron` 返回 `ForbiddenOrigin`（500 `task_forbidden_origin`）；`#[on(E, once)]` 与 `#[on(E, durable)]` 不受限，见 [Event 订阅](07-events.md)。Task 上下文按引用传给 handler，例如 Task 里发布一个 Event：

```rust
impl NormalTask for Heartbeat {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        ctx.emit(HeartbeatBeat { origin: format!("{:?}", ctx.origin()) })?;
        Ok(())
    }
}
```

测试里用 `Running::app()` 取 `&AppCtx`，要所有权时再 `.clone()`。`MapCtx` 产出 child 用 `emit_child(key, child)` 与 `emit_children`，`emit` 始终是发布 Event。prelude 以匿名方式引入这几个扩展 trait，具名路径 `kxed::AppCtxTasks` 等仍可用。进程没有安装 `TaskPlugin`、启动屏障之前或 drain 之后，提交返回 `TaskSubmitError::Closed`。

Task handler 通过 `ctx.require_state::<YourService>()?` 读取业务 plugin 提供的服务，与 HTTP handler 同一写法，`ResidentCtx` 也一样，通过 `ctx.app().config::<YourConfig>()` 读取 typed config，Map 与 Reduce 同样。这些依赖来自实际执行进程：增加实例后，每个实例使用自己的连接池和 service，业务 handler 无需改写。

Task 不继承 HTTP request 或授权 identity；租户、账户等业务标识放入任务输入，并由 handler 校验和使用。审计操作者会随任务传递：在 HTTP handler 里提交的 Task 以提交者身份执行，handler 内的 `current_actor()` 与 `ctx.actor()` 都是提交者，审计列据此记录；Cron occurrence 以 `cron` 执行，没有操作者作用域的提交以 `system` 执行。

`otel` 构建下 Task 记录还带着提交时的 trace 上下文，执行端的 `task.run` span 与提交请求同属一个 trace。

`submit` 系列方法都把 options 作为必填参数，读调用点就能看出这次提交带不带幂等键、重试与时限，提交没有简写版本。没有要改的选项时写 `TaskOptions::default()`，结果上限跟随该 Task 声明的 `max_result`，不必在调用点重复这个数字。

只有这次提交要把结果上限收得比声明更紧时才追加 `with_max_result(bytes)`，参数不得小于 `64`，也不得大于声明的 `max_result`，越界在提交时返回 `TaskOptionsError`。其余可选项同样用链式方法追加：`with_timeout`、`with_deadline`（两者互斥）、`with_retry`、`with_idempotency_key`、`with_cancellation`、`with_affinity`、`with_priority`。

`TaskHandle<T>` 有四个方法：`id()` 返回 opaque `TaskId`，`status().await` 返回 `TaskStatus`，`result().await` 等到终态并返回 `Arc<TaskOutcome<T::Output, T::Error>>`，`cancel().await` 请求取消。Drop 一个 handle 不取消 Task。

| `TaskStatus` | 含义 |
|---|---|
| `Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing` | 非终态 |
| `Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost`、`Dead` | 终态，`is_terminal()` 为真 |

`TaskOutcome` 的变体与终态对应：`Succeeded(O)`、`Failed(TaskFailure<E>)`、`Cancelled`、`DeadlineExceeded`、`Lost`。`Dead` 是 `dead_letter` 声明的失败终态，`TaskHandle::status()` 读到 `Dead`，结果仍是 `TaskOutcome::Failed`。

`TaskFailure::Business(E)` 是 handler 自己返回的 `Err`，其余变体是超时、panic、编解码、结果超限、重试耗尽、确定未执行（`NotExecuted`）、结果未知（`Indeterminate`）、记录无法读取（`Unreadable`）和无可用 executor。`TaskFailure::business_error()` 从 `Business`、`Map`、`Reduce` 与 `RetryExhausted` 里取出业务错误。

## 重试与错误分类

先按要什么选写法：

| 想要 | 写法 |
|---|---|
| 失败就结束，不重试 | 什么都不写，缺省就是这样 |
| 业务错误与 500 也重试，用尽后留给人工处理（发信、调外部接口） | 声明 `#[task(dead_letter, retry = "at_least_once")]`，每次提交带 `with_idempotency_key`；错误类型用缺省的 `AppErr` 或 `#[derive(kxed::CallFailure)]` 的枚举（其他类型编译失败），4xx 与 `Settled` 的错误不重试，直接进死信 |
| 只重试确定没执行过的 attempt，或自定次数与间隔 | 提交时 `with_retry(RetryPolicy::fixed(..))` 或 `exponential(..)`，再按需 `with_retryable_failures(&[..])` |

下面是这几样东西的细节，各个分类名字的完整对照在 [术语表的失败分类](../GLOSSARY.md#失败分类)。

默认不重试。`#[task(retry = "at_least_once")]` 把 `RetryPolicy::at_least_once()` 设为这个 Task 的缺省策略：10 次 attempt、500ms 起的指数退避，选入 `RetryableFailure::AT_LEAST_ONCE`，与 durable 订阅同一预设。

没有调用 `with_retry` 的提交与 Cron occurrence 用声明的策略，`with_retry` 覆盖它，传 `RetryPolicy::none()` 即关闭。Map 与 MapReduce 的 child 沿用 root 生效的重试策略，不读 child 类型声明的 `retry`。

`RetryPolicy::fixed(max_attempts, backoff)` 与 `RetryPolicy::exponential(max_attempts, initial)` 默认只重试确定没有运行过 handler 的 attempt，可能已经产生副作用的类别要用 `with_retryable_failures(&[..])` 显式选入，传入的集合整体替换默认集合。

`exponential` 第 n 次重试前等 `initial × 2^(n-1)`，封顶 1 小时；两种策略都再叠加最多 25% 的抖动。`RetryPolicy` 的构造方法与 `TaskOptions` 的 `with_*` 一样直接返回值，越界的次数、退避与单次时限都在 `validate` 与提交时以 `TaskOptionsError` 报出。

| `RetryableFailure` | 含义 | `fixed` 与 `exponential` 默认 |
|---|---|---|
| `NotExecuted` | 亲和目标拒绝、停机或请求未送达，handler 确定没运行 | 重试 |
| `Indeterminate` | 请求已交给远端但结果未知，handler 可能已运行 | 不重试 |
| `AttemptTimeout` | 本机 attempt 期限到期，handler 可能已产生副作用 | 不重试 |
| `Business` | handler 返回 `Err(E)` | 不重试 |
| `Panic` | handler panic | 不重试 |
| `Codec` | 输入或结果编解码失败 | 不重试 |

选入 `NotExecuted` 以外任一类别且 `max_attempts > 1` 时，必须同时给 `with_idempotency_key`，否则 `TaskOptions` 校验失败；策略写在声明上时同样如此，提交返回 `RetryRequiresIdempotency`。

选入 `Business` 后，哪些业务错误重试由 `NormalTask::should_retry(&error)` 决定，返回 `false` 表示永久失败，结局是 `TaskFailure::Business` 而不是 `RetryExhausted`。

默认实现与 [durable 订阅](07-events.md)调用同一个判定 `CallFailure::retry_class()`：缺省的 `AppErr` 与 `#[derive(CallFailure)]` 的错误枚举里，`Settled`（4xx、业务拒绝）不重试，503、502、504、带重试分类的框架错误和没有记录分类的 500（`AppErr::internal`，包括 `transparent` 变体里包着的）重试。

声明 `retry = "at_least_once"` 的 Task 与 durable 订阅一样要求被重试的错误类型实现 `CallFailure`（map 与 map_reduce 检查 child 的错误类型），否则编译失败。只在提交点用 `with_retry` 选入 `Business` 时宏看不到策略，没有实现 `CallFailure` 的错误类型一律重试，所以 Task 要区分拒绝与瞬时故障时给错误加 `#[derive(kxed::CallFailure)]`。

要换判定就覆写 `should_retry`，其余情况交回 `error.retry_class() != FailureClass::Settled`；`class()`、`retry_class()` 与 `may_have_executed()` 各自回答什么，两道闸门与同名变体的对照见 [术语表的失败分类](../GLOSSARY.md#失败分类)。

## 提交与读取结果的错误

提交（`submit` 等）、`status()`、`result()`、`cancel()` 与 `TaskService::lookup` 的错误都实现了到 `AppErr` 的转换，handler 里直接写 `?`。状态码按「重试会不会重复执行」划分，规则与其他能力共用，汇总见 [SPEC 的跨能力调用一览](../SPEC.md#121-跨能力调用一览)：

| 状态码 | code | 含义 |
|---|---|---|
| 503，带 `Retry-After: 1` | `task_closed`、`task_no_executor`、`task_admission_timeout`、`task_results_full`、`task_storage_unavailable`、`task_storage_overloaded`、`task_owner_unavailable` | 确定没有写入或没有执行，客户端可以退避重试 |
| 504 | `commit_unknown`，响应多一个 `task_id`（Cron 为 `schedule_id`） | 存储提交结局未知，Task 可能已经接纳。客户端按 `task_id` 查询，不要直接重提交 |
| 504 | `task_timeout` | 控制操作超时，操作可能已生效 |
| 413 | `task_too_large` | 输入或声明的结果超过配置上限 |
| 400 | `task_invalid_trigger`、`task_invalid_page`、`task_invalid_key`、`task_invalid_idempotency_key`、`task_invalid_affinity_key`、`task_invalid_deadline`、`task_invalid_id` | 请求给出的触发时间、分页参数、key、幂等键、亲和 key、截止时刻或 id 文本非法；`IdempotencyKey::new`、`CronSchedule::parse`、`TaskId::from_str` 等在 handler 里直接 `?` |
| 409 | `task_idempotency_conflict`、`task_cancelled` | 幂等键已被内容不同的提交占用，或提交前已被取消 |
| 404 | `task_not_found` | id 从未存在、记录已回收，或类型、版本与声明不符 |
| 410 | `task_result_expired` | 终态结果已超过 `tasks.results.ttl`，记录仍在宽限期内 |
| 500 | `task_internal` | 存储损坏、编解码与代码里写死的配置违规等内部错误，响应体固定为 `internal error`，原文只写日志 |
| 500 | `task_forbidden_origin` | 在每进程订阅 `#[on(E)]` 里提交 Task 或建 Cron 计划，改到 `#[on(E, once)]`、`#[on(E, durable)]` 或发出 Event 的一侧 |

要让客户端安全重试提交，从请求里取一个稳定的幂等键（例如 `Idempotency-Key` 请求头）放进 `with_idempotency_key`；同一键的重复提交拿回同一个 `TaskId`。

`status()` 不阻塞，返回当前状态的快照；`result()` 一直等到终态才返回。提交之后立刻调 `status()` 通常拿到 `Queued` 或 `Running`，用 `TaskStatus::is_terminal()` 判断是否已经结束。要让 HTTP 请求立即返回、调用方稍后再来查，就把 `handle.id()` 交给调用方，之后在 `TaskService` 上调 `lookup::<T>(id)` 重新拿回一个 typed handle。

## 死信、优先级与队列

失败后要人工处理的 Task 声明 `dead_letter`。重试用尽、不可重试的业务错误、panic、attempt 超时、编解码失败与接管用尽丢失都让它进入 `Dead`，按 `tasks.dead_letter_retention`（默认 `7d`）保留；`Cancelled` 与 `DeadlineExceeded` 不进入死信。运维入口在 `TaskService` 上：

```rust
#[task(dead_letter)]
pub(crate) struct ChargeCard {
    order: u64,
}

async fn replay(ctx: AppCtx) -> Result<(), AppErr> {
    let service = ctx.require_state::<kxed::TaskService>()?;
    let page = service.dead_letters(kxed::DeadLetterQuery::default()).await?;
    for letter in page.letters {
        service.requeue_dead(letter.id).await?;
    }
    Ok(())
}
```

`dead_letters` 按死信时刻分页，`identity` 可过滤某一类声明，`limit` 取 1..=256（默认 64），`next` 是下一页的游标。`requeue_dead(id)` 原子地删除死信，用同一声明、输入、幂等键与优先级接纳一个新 `TaskId`，attempt 从 0 开始，不带原来的截止时刻；旧 id 之后读作不存在。

`purge_dead(ids)` 让至多 256 条死信立即过期，由终态回收删除。内存模式没有死信，`dead_letter` 声明在内存模式下注册失败。把这三个方法包成受 token 保护的运维 HTTP 路由的完整写法，见 [task-queues 示例](../../examples/task-queues/README.md)；包成一次性命令的写法见[管理命令](09-commands.md)。

积压用 `TaskService::backlog()` 统计：按声明（identity 与 version）与状态给出共享存储里未结束的记录数，各进程读到同一结论；整次统计受 `tasks.storage.startup_timeout` 约束，超时返回 `TaskControlError::Timeout`，内存模式返回空列表。`kxed_task_*` 指标只反映本进程，看集群积压用它。task-queues 示例的运维路由也包含这个接口。

优先级用 `#[task(priority = "high")]` 声明，单次提交用 `TaskOptions::default().with_priority(kxed::TaskPriority::Low)` 覆盖，覆盖值不进入幂等指纹。同一队列内先领取、先执行高优先级，同级按到期时刻；持续的高优先级流量会让低优先级一直等待，需要隔离时用队列。Cron occurrence 用声明的优先级，`schedule_cron` 的 options 给出不同优先级时返回 `TaskOptionsError::CronPriority`。

队列把一类 Task 的并发与其他 Task 隔开，例如报表导出不应占满全部执行槽：

```toml
[queues.reports]
concurrency = 2
```

这段写在 `config/tasks.toml`，声明处写 `#[task(queue = "reports")]`。同队列的 Task 在每个进程（含入站的远端执行）同时运行不超过 `concurrency` 个，名额用尽时其他队列照常执行。`consume = false` 的进程不从存储领取这个队列，本机提交仍受它的并发约束。

环境变量写法是 `KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2`：变量名一律大写，加载时整个键转成小写再匹配，所以含大写字母或 `.` 的队列名只能写在配置文件里，含 `-` 的只能经 Compose 或 Kubernetes 的 env 设置，见[配置参考](../CONFIGURATION.md)的 `tasks.queues.<name>.concurrency` 一行。声明了未配置的队列时 `TaskPlugin` 在注册阶段拒绝启动。

## 发送事务邮件

框架不带邮件客户端，回执与通知类邮件由应用用成熟的 SMTP 库（例如 lettre）或邮件服务 SDK 发送，范围见 [SPEC 第 1.1 节](../SPEC.md#11-能力边界)。发信首选写在 `#[on(E, durable)]` 订阅里：durable 订阅本身是一条持久 Task，自带指数退避重试（10 次、起始 500ms）并选入 `Business`，失败按 `retry_class()` 分流，用尽或不可重试时进死信。

SMTP 的 4xx 回复表示服务器没有收下，返回 503（`NotExecuted`），按退避重试；连接或读写中断时邮件可能已被收下，返回 502 `mail_interrupted`（`Indeterminate`），同样按退避重试，由固定的 `Message-ID` 让收件端识别重复；地址非法或服务器永久拒收（5xx 回复）返回 4xx，判为 `Settled` 直接进死信，不再重发。

发信客户端在 main 里建好，用 `App::provide(mailer)` 放进 AppState。可编译的完整写法在 [mailer 示例](../../examples/mailer/README.md)：`src/mail.rs` 的 `send_receipt` 用 lettre 0.11 发出回执并按上面的规则把 SMTP 结果转成 `AppErr`，`src/tests.rs` 用一个最小 SMTP 服务端验证接受、永久拒收、4xx 临时拒收与 DATA 之后断开四种结局。本篇工程不引入 lettre。

用 durable 订阅发信时，`#[on(OrderPaid, durable)]` 的 handler 从 `ctx` 取出 mailer 后直接调用 `send_receipt`，发布方用 `emit_durable` 发出 `OrderPaid`；订阅与 `emit_durable` 的规则见 [Event 订阅](07-events.md)，完整代码在 mailer 示例的 `src/paid.rs`。

发布方要在 `CommitUnknown` 之后安全重发时改用 `emit_durable_with_key(IdempotencyKey::new(format!("order:{customer}:{order_id}"))?, OrderPaid { .. })`，同一用户对同一订单重发不会多投递。

至少一次意味着 SMTP 已经收下、确认却在途中丢失时会再发一次；SMTP 本身没有幂等键，用 `ctx.durable_delivery_key()` 拼出固定的 `Message-ID`，收件端能识别重复。不能接受重复时，在业务库里按订单号记下已发送，发信前先查；邮件服务 API 支持幂等键时传订单号。mailer 示例的 `src/paid.rs` 就是这种写法，`POST /orders/{order}/paid` 发布事件，测试验证回执经订阅发出且 `Message-ID` 来自投递键。

发信也可以写成 Normal Task，但 Normal Task 默认不重试、不进死信：SMTP 一次 503 就结算为 `Failed(Business)`，邮件不再发出。

要得到与 durable 订阅相同的结局，在声明上写 `#[task(dead_letter, retry = "at_least_once")]`：`at_least_once` 与 durable 投递是同一个预设（10 次、500ms 起的指数退避，选入 `NotExecuted`、`Indeterminate`、`AttemptTimeout`、`Business` 与 `Panic`，只有 `Codec` 不重试），框架新增类别时两边一起更新。

它选入了可能已运行的类别，每个提交点都要带 `with_idempotency_key`，否则提交返回 `RetryRequiresIdempotency`。改在提交点用 `with_retryable_failures` 只选一部分时，少了 `Indeterminate`，N>1 下交给其他进程执行、结果未知的 attempt 直接结算为 `Failed(Indeterminate)`；少了 `Panic`，handler panic 一次就结束，两种情况 durable 订阅都会退避重发。

`run` 调用同一个 `send_receipt`，返回 503 与 502 的错误按 `retry_class()` 重试，4xx 首次即进死信。mailer 示例的 `POST /orders/{order}/receipt` 是这种对照写法：`SendReceipt` 声明 `dead_letter` 与 `retry = "at_least_once"`，`queue_receipt` 只给幂等键，以 JWT subject 加订单号作键。两条路径的收件人都取自 JWT 的 `email` claim，不来自请求体，否则任何客户端都能让服务向任意地址发信。

## 参考

- [SPEC 的封闭类型和声明](../SPEC.md#71-封闭类型和声明)：`#[task]` 参数与上限
- [Task 存储协议](../../capabilities/task/STORAGE.md)
- [task-queues 示例](../../examples/task-queues/README.md)：优先级、队列、死信与命名 Cron
- [mailer 示例](../../examples/mailer/README.md)：事务邮件
