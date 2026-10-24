# Background tasks

This page declares a word-count Task with `#[task]`; an HTTP handler submits it and waits for the result.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-tasks"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/jobs.rs`:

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

`src/main.rs`:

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

Task is the only background work model in kxed: immediate, scheduled, delayed, periodic and distributed computation all go through it. `#[task]` goes on `impl NormalTask for T`, and the output and error types come from the signature of `run`; the input struct writes its own serde derives.

Declaring is registering: `#[task]` records the declaration in inventory and everything is registered together at startup, so `App` has no Task registration call. Map and MapReduce go on `impl MapTask` and `impl MapReduceTask`; the types are in `kxed::task`.

The Task storage location is taken in this order: `tasks.storage.url` when it is set; otherwise the business database when the application uses SeaORM and `database.url` names an SQL database (other than in-memory SQLite), so `.within(&txn)` does not need the same URL written twice; with neither, once the first Task declaration exists `cargo run` creates the Task storage file `kxed-tasks.sqlite` and its `-wal` and `-shm` files in the working directory; add `kxed-tasks.sqlite*` to `.gitignore`. An application with no Task declaration and no durable subscriber opens neither the default file nor the inherited business database as Task storage, and creates no Task tables in its business database.

When the Task storage follows an SQLite business database that takes heavy writes and `.within` is not needed, set `tasks.storage.url` to move the Task storage to a separate file so the two no longer contend for one write lock. When the Task storage follows an SQLite business database, open business transactions that read before writing with `db.begin_write().await?`; a deferred `begin()` can fail with 503 `task_storage_unavailable` when it upgrades to the write lock, see [Troubleshooting](troubleshooting.md).

A successful submission means the storage has confirmed admission, not that the handler has finished. Instances sharing a work queue configure the same `tasks.storage.url` and `tasks.storage.namespace`, and a restart recovers unfinished tasks and schedule cursors, see the [Task storage protocol](../../../capabilities/task/STORAGE.md).

## Verification

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"one two three"}' http://127.0.0.1:8080/digest; echo
```

Expected output:

```text output
{"words":3}
```

## Declaration parameters and renames

Every parameter of `#[task]` (`name`, `aliases`, `dead_letter`, `encrypted`, `priority`, `queue`, `retry`, `exclusive`, `exclusive_policy`, `unique`, `unique_until`, `rate`, `global_concurrency`, `slow`, the limits) can be omitted; values and defaults are in [SPEC's closed types and declarations](../../SPEC.md#71-封闭类型和声明). The input and result limits default to the protocol limits, so write them only to tighten them. When the input carries sensitive fields such as phone or ID numbers, write `#[task(encrypted)]`: storage then holds the input and the `ctx.checkpoint` progress only as ciphertext under `app.key`, which must be configured first.

Durable records find their handler by the declared `name`, which defaults to the type name. When renaming the type of a Task already in production, write `#[task(name = "WordCount")]` to pin the old name; or keep the new name and put the old one in `aliases`. The rules and the check report are in [SPEC's cross-process names and renames](../../SPEC.md#712-跨进程名字与改名).

## Submission and results

The snippets in this section and the next use `TaskId`, `TaskStatus` and `RetryPolicy`, which are not in the prelude, so a file that uses them starts with `use kxed::task::{RetryPolicy, TaskId, TaskStatus};` and `use std::time::Duration;`.

`ctx.submit(task)` returns a builder; awaiting it directly submits immediately, and settings are chained first when needed:

| Form | Effect |
|---|---|
| `.at(when)`, `.after(delay)` | Run at an absolute time or after a delay |
| `.key(k)`, `.maybe_key(option)` | Idempotency key: resubmitting with the same key gets back the same Task; needed only when clients resend requests. Use `maybe_key` when the key comes from an optional request header; `None` sets no key |
| `.unique(k)`, `.unique_until_started(k)`, `.unique_until_finished(k)` | Unique key: until the Task with the same key finishes (or, with `unique_until_started`, starts running), submitting again returns it instead of queueing another. `.unique(k)` replaces only the declared `unique` key and keeps the stage from `unique_until`; the other two replace the key and fix the stage regardless of the declaration, see [Deduplication and concurrency limits](#deduplication-and-concurrency-limits) below |
| `.exclusive(k)`, `.exclusive_or_skip(k)`, `.exclusive_or_queue(k)` | Exclusive key: one Task per key runs at a time; a later one waits (`Queue`) or ends as `Cancelled` when its turn comes (`Skip`), depending on the disposition. `.exclusive(k)` replaces only the declared `exclusive` key and keeps the disposition from `exclusive_policy`, so reading the call site means checking the declaration; the other two replace the key and fix the disposition to `Skip` and `Queue` regardless of the declaration |
| `.retry(policy)` | Overrides the declared retry policy; `RetryPolicy::none()` turns retries off |
| `.timeout(d)`, `.deadline(at)` | Total execution time limit; pick one of the two |
| `.priority(p)`, `.affinity(a)`, `.cancellation(token)` | Priority, placement affinity and cancellation token of this submission |
| `.max_result(bytes)` | Tightens this submission's result limit below the declaration |
| `.within(&txn)` | Admitted inside the caller's sea-orm transaction; if the transaction rolls back, the Task does not exist. Open the transaction with `db.begin_write().await?`; the Task storage must be on the database the transaction is on, which is the default when only `database.url` is written; the causes and fixes of its errors are in [Troubleshooting](troubleshooting.md) and [SPEC section 7.4](../../SPEC.md#74-deadlineretry-和幂等) |
| `.then(next)`, `.catch(fallback)` | Submit `next` after this one succeeds, or `fallback` when any Task of the chain fails; see [Failed hooks and chains](#failed-hooks-and-chains) |

For example `ctx.submit(task).after(Duration::from_secs(5)).key(order_key).await?`. The key is validated at `.await`, and an invalid one returns 400 `task_invalid_idempotency_key`. Submit a batch of one Task type at once with `ctx.submit_all(tasks).await?`: at most 1000 Tasks, handles come back in the same order, and with durable storage the batch is admitted entirely or not at all; the contract is in [the SPEC capability boundary](../../SPEC.md#11-能力边界).

Any context can submit: HTTP, WebSocket, business TCP and UDP, Task, Resident and Event subscriptions all write it the same way. The only exception is an `#[on(E, every_process)]` subscription, which runs once on every process; submitting inside it returns 500 `task_origin_forbidden`, see [Event subscriptions](07-events.md).

A Livecell page action has no `AppCtx` and gets one through the `LivecellAppCtx` from `LivecellPlugin::app_ctx()`, and calls kxed as `self.app.call(|app| async move { app.submit(task).await }).await?`: `?` turns a failure into a `LiveError` in a page `event` and into a `ResourceError` in a Fly Resource service, see [page actions calling kxed capabilities](../../LIVECELL.md#页面动作调用-kxed-能力).

Task contexts are passed to handlers by reference, for example publishing an Event from a Task:

```rust
#[task]
impl NormalTask for Heartbeat {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        ctx.emit(HeartbeatBeat { origin: format!("{:?}", ctx.origin()) }).await?;
        Ok(())
    }
}
```

Task handlers read dependencies with `ctx.require_state::<T>()?` and `ctx.config::<C>()?`, the same as HTTP handlers, and the dependencies come from the process that actually executes the task. A Task does not inherit the HTTP identity; business identifiers such as tenants and accounts go into the task input and are checked again when the task runs. Only the audit actor (`TaskCtx::actor()`) travels with the task: it is the submitter and only records who started the write; it is not an authorization identity.

`.await` gives a `TaskHandle<T>`:

| Method | Effect |
|---|---|
| `id()` | The opaque `TaskId`; put it straight into a JSON response, where it and URLs carry it as a 32-digit hexadecimal string |
| `status().await` | A snapshot of the current state; does not block |
| `output().await` | Waits for the final state; returns the output of `run` on success, and every other outcome is a `TaskOutputError`, which a handler uses with `?` directly; while this process still caches the result each call copies it, so keep the first value when a large result is read more than once |
| `outcome().await` | Waits for the final state and returns `Result<Arc<TaskOutcome>, ResultReadError>`, with the full `TaskOutcome` in `Ok`; use it when each outcome needs its own handling |
| `cancel().await` | Requests cancellation; dropping a handle does not cancel the Task |

A business error from `output()` converts back into `AppErr` unchanged, while cancellation, deadline and loss each have fixed status codes and codes, see [SPEC section 7.2](../../SPEC.md#72-taskidhandle状态和结果). The non-final states of `TaskStatus` are `Scheduled`, `Queued`, `Running`, `Mapping`, `WaitingChildren` and `Reducing`, and the final ones are `Succeeded`, `Failed`, `Cancelled`, `DeadlineExceeded`, `Lost` and `Dead`. It serializes and displays as snake_case, so it can go straight into a JSON response.

To let the HTTP request return immediately and the caller come back later, return `handle.id()`; the status route takes the id with `Path<TaskId>` and gets the handle back with `ctx.lookup_task::<WordCount>(id).await?`:

```rust
async fn count_status(ctx: AppCtx, Path(id): Path<TaskId>) -> Result<Json<TaskStatus>, AppErr> {
    let handle = ctx.lookup_task::<WordCount>(id).await?;
    Ok(Json(handle.status().await?))
}
```

`TaskId` goes in and out of `Json`, `Path` and `Query` as a string; a malformed id in the path makes the extractor return 400 `invalid_path`, and a missing one or one of another type returns 404. With the id text in hand, `lookup_task` takes a `&str` as well, and malformed text returns 400 `task_invalid_id`.

## Retries and error classes

Writing nothing means no retries (`RetryPolicy::none()`): the Task ends at its first failure. To retry, pick one of two tiers:

| You want | Write | Error type check |
|---|---|---|
| A failure ends the Task | Nothing | None |
| Basic tier: retry only failures that certainly did not run, with your own count and interval | `.retry(RetryPolicy::fixed(5, Duration::from_secs(1)))`, `RetryPolicy::exponential(..)`, or `RetryPolicy::steps(5, &[Duration::from_secs(1), Duration::from_secs(30)])` for one wait per retry (the last entry repeats once the table runs out) | None |
| Idempotent tier: retry failures with an unknown result too, at most 10 runs in total, waiting 500ms × 2^(n-1) before retry n (0.5s, 1s up to 128s) plus up to 25% jitter | Declare `#[task(retry = "at_least_once")]` | The error type must implement `CallFailure` at compile time |
| The same, for one submission only or with your own count and interval | `.retry(RetryPolicy::at_least_once())` at the submission point, or append `.idempotent()` to a basic-tier policy | Not checked; an error without `CallFailure` is always retried as unknown |
| Move the Task to dead letters for a person once retries run out | Declare `#[task(dead_letter)]`; with only `.idempotent()` the Task ends as Failed and does not appear in dead letters | None |

Whether to retry depends only on the class of the failure: failures that certainly did not run (`NotExecuted`) are retried by both tiers, failures with an unknown result (`Indeterminate`) only by the idempotent tier, and failures whose outcome is settled (`Settled`) by neither.

A business error returned by the handler is classified by its `class()`. The default `AppErr` is classified by status code: 503 certainly did not run, 4xx is settled, and any other 5xx is unknown; the 500 of `AppErr::wiring` and `AppErr::invariant` records a settled outcome. A custom error enum writes `#[derive(CallFailure)]` and declares the class per variant; an error type that does not implement `CallFailure` is treated as unknown. With the submission-point forms, an error such as `String` is always retried as unknown under the idempotent tier, so even a failed argument validation is retried until the attempts run out; add `#[derive(CallFailure)]` to the error type or use `AppErr` first.

Once you pick the basic or the idempotent tier, retries follow the class of the error the handler returned, not whether the handler ran. When `run` writes to the database and then uses `?` on a framework error such as `Reject::Busy` from a full `ctx.emit(..).await`, that error is a 503 `NotExecuted`, and both tiers run the whole handler again. Write `.after_side_effect()?` for a `?` after a committed side effect; it turns such errors into unknown results, see [Returning errors](02-http.md#returning-errors).

An error type that is a `#[derive(CallFailure)]` enum uses the same form: add a unit variant such as `Interrupted` with `#[call_failure(code = "charge_interrupted", class = indeterminate, after_side_effect)]`, write `.after_side_effect()?` after the side effect as well, and the error lands in that variant as an unknown result. To keep the original error, write the variant as `Interrupted(SideEffectFailure)`; it is serialized with the Task result.

A Task declaring `retry = "at_least_once"` requires its error type to implement `CallFailure`, or compilation fails with the first line `` `String` does not implement `CallFailure`, so its failure class is unknown `` (with your error type in place of `String`), and the `required by a bound` line points at `RetryNeedsCallFailure`; Map and MapReduce retry the child, so the line names `RetryNeedsChildCallFailure` and the first line carries the child's error type. The full map of class names is in the [glossary's failure classes](../../GLOSSARY.md#失败分类).

The idempotent tier means the handler's side effects on external systems may happen more than once. Deduplicate with `ctx.delivery_key()`: every attempt of the same record gets the same key, which is the `.key(..)` of the submission when one was given.

When a Task works through a large batch, write `ctx.checkpoint(&offset).await?` after each chunk; after a retry or a takeover by another process, `ctx.last_checkpoint::<u64>()?` reads back the last progress written and the work continues from there, see [kxed-task's business checkpoints](../../../capabilities/task/README.md#业务检查点). When an outside condition is not met yet (the upstream invoice is not out), write `ctx.snooze_for(Duration::from_secs(600))?` and return `Ok`: this run does not settle, the same attempt runs again 10 minutes later without spending a retry, and a snooze is at most 30 days. With N>1 both keep working when the Task is forwarded to another process (it has `.affinity(..)`, or the explicit in-memory mode balances it there): the progress goes back to the process that holds the run and is written there.

## Task middleware

Work that every Task does around `run` (checking that a dependency is available, writing uniform logs) becomes one `TaskMiddleware` registered with `App::task_middleware(m)`; every attempt passes through it, and the one registered first is the outer one. Inside `handle(ctx, next)`, `next.run().await` runs the inner middleware and the handler; the code is in [kxed-task's Task middleware](../../../capabilities/task/README.md#task-中间件). When a middleware returns `Err`, the attempt fails and is retried by the class rules of the previous section; a 503, for example, certainly did not run, and the handler does not run this time. An `Err` returned after the handler finished counts as an unknown result. Logic that only some Tasks need stays an ordinary function called from their `run`.

## Errors from submitting and reading results

The errors of submission, `status()`, `output()`, `cancel()` and `lookup_task` all convert to `AppErr`, so handlers use `?` directly. Clients act on the status code:

| Status | What the client does |
|---|---|
| 503 with `Retry-After` | Certainly not written or executed; back off and retry |
| 504 `task_commit_unknown`, with `task_id` in the response | The submission may have been admitted; query by `task_id` instead of resubmitting directly |
| 4xx | The request itself is wrong or conflicts; fix it according to the code and submit again |
| 500 | Internal error; the body is fixed to `internal error` |

To let clients resend submissions safely, take a stable idempotency key from the request and put it into `.key(..)`; when it comes from the `Idempotency-Key` header, take `Option<kxed::http::extract::IdempotencyKeyHeader>` as a handler parameter and pass it to `.maybe_key(..)`, see [Idempotency-Key header](02-http.md#idempotency-key-header). Every code is in [SPEC's cross-capability calls at a glance](../../SPEC.md#121-跨能力调用一览).

## Failed hooks and chains

To notify operators or undo business state when a Task finally fails, write `failed` in the impl block:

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

`failed` runs at least once after the Task settles as `Failed` or enters the dead letters, with the original Task value and the final failure; cancellation, an exceeded deadline and loss do not trigger it. When a process crashes halfway through the hook, the hook runs again, so external side effects such as alerts or rollbacks must be idempotent; deduplicate them with `ctx.delivery_key()`. A hook that fails itself is not retried and does not trigger another hook. To run B after A succeeds and alert when any step fails, chain them at the submit site:

```rust
ctx.submit(ImportOrders { batch })
    .then(RebuildReport { batch })
    .catch(NotifyOperator { batch })
    .await?;
```

Several `.then` calls run in order; when one fails the rest are not submitted, and `.catch` takes the failure of any Task in the chain. Map and MapReduce accept the same calls, so `.then` is the completion callback of a whole batch of children; read the progress with `handle.progress().await?`. A follower is stored in the same storage write as the terminal state of the Task before it, so a crash neither loses it nor adds a second one. The follower itself runs at least once, so deduplicate external side effects with `ctx.delivery_key()`. Failed hooks and chains both need durable Task storage.

## Deduplication and concurrency limits

There are three ways to deduplicate, and the concurrency limits range from one process to the whole cluster. Pick by what you need:

| You want | Write | Laravel counterpart |
|---|---|---|
| A client resending the same request does not submit twice | `.key(k)` idempotency key; the same key with the same content returns the same Task | No built-in counterpart |
| Keep a single pending Task for one piece of work; submitting again before it finishes returns it | Declare `#[task(unique = "order:{order_id}")]` or submit with `.unique(k)` | `ShouldBeUnique` |
| The same, but allow another one once it starts running | Add `unique_until = "started"` to the declaration, or submit with `.unique_until_started(k)` | `ShouldBeUniqueUntilProcessing` |
| Tasks with the same key never run at once; later ones wait | Declare `#[task(exclusive = "account:{account_id}")]`, or submit with `.exclusive(k)` (keeps the declared `exclusive_policy` and waits when none is declared) or `.exclusive_or_queue(k)` | `WithoutOverlapping` |
| Tasks with the same key never run at once; later ones are dropped | Add `exclusive_policy = "skip"` to the declaration, or submit with `.exclusive_or_skip(k)` | `WithoutOverlapping` with `dontRelease()` |
| A rate and a running limit summed over all processes | Declare `rate = "60/1m"`, `global_concurrency = 2` | `RateLimited`, `Redis::funnel` |
| Concurrency of one kind of Task in this process | `#[task(queue = "reports")]` plus `tasks.queues.<name>.concurrency`; change it at run time with `./app task queue update <queue> --concurrency <n>` or `set_queue_concurrency` | Worker count of the queue |
| Concurrency of every Task in this process | `tasks.concurrency` | Number of worker processes |

When charges for the same account must not run in parallel, declare an exclusive key on the Task; `{account_id}` in the template takes the Task's own field:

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

Tasks with the same key run one at a time across all processes, and a later one waits until the earlier one finishes; one declared with `exclusive_policy = "skip"` or submitted with `.exclusive_or_skip(k)` ends as `Cancelled` when its turn comes and the handler does not run; when a Task declared with `exclusive_policy = "skip"` or `unique_until = "started"` must queue or block until finished at one submit site, write `.exclusive_or_queue(k)` or `.unique_until_finished(k)` there instead of declaring a second Task. A Map or MapReduce root holds its exclusive key until the whole graph ends; its children do not inherit it.

When a Task that calls a third-party API declares `rate = "60/1m"` and `global_concurrency = 2`, at most 60 start per minute and at most 2 run at once across all processes, and the excess stays in the queue without using up retries. Limits written together each apply, and the tightest one wins. Unique keys, exclusive keys and both cluster-wide limits need durable Task storage; the contract is in [SPEC section 7.11](../../SPEC.md#711-死信优先级与队列分组).

## Dead letters, priorities and queues

A Task whose failures need manual handling declares `dead_letter`; exhausted retries or non-retryable failures put it into `Dead`, kept for `tasks.dead_letter_retention`. Day to day, handle them with the [operations commands](09-commands.md) built into the binary: `./app task dead list` lists the dead letters and why they failed, `./app task dead retry <id>` replays one, `./app task dead retry --all --name <task>` replays the dead letters of one declaration, and `./app task dead purge <id>` removes one (it asks for confirmation on a terminal; scripts pass `--force`).

Replay everything with `--all` instead of looping in an HTTP route: it runs in the command process, which `server.http.handler_timeout` (30s by default) does not bound; one run handles at most 10000 letters, and when letters remain the result carries `next` and `--all --after <next>` continues from it, so exiting 0 does not mean every letter was replayed, see [the built-in command table](09-commands.md#built-in-commands). The alert `KxedTaskDeadLettered` reports records entering the dead letters, and the full flow with the built-in commands is in the [task-queues example](../../../examples/task-queues/README.md#死信运维).

To list, replay or purge dead letters page by page from your own routes, the entry points are `dead_letters`, `requeue_dead_letters`, `requeue_dead` and `purge_dead` on the `kxed::task::TaskService` that `ctx.tasks()?` returns, one page per request; the handler, the paging cursor and the result of a call interrupted halfway are in [kxed-task's dead letters from your own routes](../../../capabilities/task/README.md#在自己的路由里处理死信), and writing your own command in [Operations commands](09-commands.md#write-a-command).

Priority is declared with `#[task(priority = "high")]` and overridden per submission with `.priority(kxed::task::TaskPriority::Low)`. Within one queue higher priority runs first, and sustained high-priority traffic keeps low priority waiting; use queues when isolation is needed.

A queue isolates the concurrency of one kind of Task from other Tasks, and the declaration alone is enough to run:

```rust
#[task(queue = "reports")]
impl NormalTask for ExportReport {
    async fn run(self, _: &TaskCtx) -> Result<String, AppErr> {
        Ok(format!("{}.csv", self.name))
    }
}
```

A declared queue exists automatically with the concurrency of `tasks.queues.default_concurrency`. To limit one queue on its own, write `[queues.reports]` and `concurrency = 2` in `config/tasks.toml`. A configured queue name that no declaration uses fails startup, which catches spelling mistakes; the key forms are in the [configuration reference](../../CONFIGURATION.md). To move a Task to `default` or another declared queue without changing code, write `[routes]` and `ExportReport = "default"` in the same file; a name that matches no declaration fails startup as well.

A queue can be paused and resized while running: `./app task queue pause reports --for 10m` pauses the reports queue for ten minutes, `./app task queue resume reports` resumes it early, `./app task queue update reports --concurrency 2` sets the concurrency in each process to 2 and `--reset-concurrency` drops it, and `./app task queue list` shows the state. Both controls reach every process sharing the Task storage within one poll interval; Tasks already running finish.

In code, write `ctx.tasks()?.pause_queue("reports").await?`, `pause_queue_for` (the `--for` of the command), `resume_queue` and `set_queue_concurrency("reports", Some(2))` (`None` is `--reset-concurrency`). Exclusive keys and cluster-wide limits are in the previous section, [Deduplication and concurrency limits](#deduplication-and-concurrency-limits).

A Task that declares retries without `dead_letter` keeps its last failure only for `tasks.results.ttl`; one whose retry policy is not `idempotent()` stops at a failure with an unknown outcome instead of retrying. `config check` and startup each write a warn naming such declarations. To find Tasks that got slow while running, set `tasks.slow_threshold`: each attempt that runs longer writes one WARN; a declaration that is slow by nature writes `#[task(slow = "5m")]` to get its own threshold, and `slow = "0s"` turns it off, see the [configuration reference](../../CONFIGURATION.md).

## Sending transactional mail

The framework ships no mail client; receipt mail is sent by the application with a mature SMTP library (for example lettre). Prefer sending from a durable subscription: it is itself a durable Task, retried with the `at_least_once` policy, and dead-lettered when exhausted or non-retryable.

```rust
#[on(OrderPaid, durable)]
async fn mail_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> {
    let mailer = ctx.require_state::<Mailer>()?;
    let message_id = format!("<receipt-{}@example.com>", ctx.delivery_key().as_str());
    send_receipt(&mailer, &message_id, event.order_id, &event.email).await
}
```

The publisher writes `ctx.emit(OrderPaid { .. }).key(format!("order:{customer}:{order}")).await?`; with the key, resending the same order for the same user does not deliver twice to durable subscribers (default and `every_process` subscribers run on every resend). The rules for subscribing and publishing are in [Event subscriptions](07-events.md).

`send_receipt` turns the SMTP result into an `AppErr` of the matching class: a 4xx reply means the message was certainly not taken, so it returns 503; a dropped connection may come after the message was taken, so it returns 502; an invalid address or a permanent rejection returns a 4xx and goes straight to the dead letters. The `Message-ID` comes from the delivery key, so the receiving side can recognize duplicates caused by retries.

The same outcomes can be written as a Normal Task: declare `#[task(dead_letter, retry = "at_least_once")]` and have `run` call the same `send_receipt`; the submission needs no extra arguments. The complete code and tests of the four SMTP outcomes are in the [mailer example](../../../examples/mailer/README.md).

## Calling third-party HTTP APIs

Tasks and durable subscribers call third-party APIs with `ctx.http()?` too; each attempt is bounded by the time left before the Task deadline (`.deadline(..)` or `.timeout(..)` at submission), and failures are classified as in [retries and error classes](#retries-and-error-classes). The usage is in [JSON API: calling third-party HTTP APIs](19-api.md#calling-third-party-http-apis).

## Testing

`kxed::testing::TestApp` records the Task submissions this process admitted, and `submissions::<T>()` returns the submissions of one Task type in submission order, so a test asserts what a handler submitted. `TestApp` lives in the kxed `testing` feature and is enabled for tests only.

Append to the end of `Cargo.toml`:

```toml
[dev-dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
```

Create `src/tests.rs`:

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

`src/main.rs` declares the test module; at this point the complete content of `src/main.rs` is:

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

Then run `cargo test`. The test lives in the binary's own modules, not under `tests/`; the reason is in [HTTP automated tests](02-http.md#automated-tests).

Tasks still run. To assert the submission without running the handler, override `tasks.execution.enabled = false` on `kxed::testing::config()` and pass it to `App::config`. Refused submissions (for example an input over `max_input`) are not recorded, and neither are submissions in `TestCluster` child processes. A submission with `.within(&txn)` appears in the record when the transaction has committed and this process claims it for execution, so it follows claim order after the other submissions, and one with `.after(..)` or `.at(..)` appears only once it is due and claimed; it never appears after a rollback, matching whether the Task itself exists; with `tasks.execution.enabled = false` it does not appear either.

When the test configuration overrides only `database.url`, Task storage stays in that business database by the same rule as a deployment, so `.within(&txn)` needs no `tasks.storage.url`; a `sqlite::memory:` `database.url` is not followed (each pool is its own database, and `.within` returns 500 `task_transaction_database_mismatch`), so point the business database at a temporary file to test `.within`. With neither set, Task storage is an in-memory SQLite.

Submissions with `.within` reach the record asynchronously; before asserting, write `app.wait_until("the word count is admitted", |app| app.submissions::<jobs::WordCount>().len() == 1).await;`, bounded by `EVENT_LIMIT`.

Each entry of `submissions::<T>()` is a `Submission<T>` carrying the decoded input and the submit options (`input`, `priority`, `run_at`, `key`, `deadline`, `exclusive`, `unique`); `unique` is a `kxed::task::Unique` whose `policy()` returns `UniquePolicy`, `exclusive` is a `kxed::task::Exclusive` whose `policy()` returns `ExclusivePolicy`, and both have `key()`, for example `submission.unique.as_ref().map(Unique::key) == Some("order:7")`.

`assert_submitted::<T>(|submission| ..)`, `assert_submitted_times::<T>(n)` and `assert_nothing_submitted()` list the recorded submissions as JSON when they fail.

`app.tasks()?` is the same method as `ctx.tasks()?` in a handler and returns this process's `TaskService`: trigger a schedule with `app.tasks()?.trigger_cron(schedule.id()).await?` and wait for the result with `app.app().lookup_task::<T>(id).await?.output().await?`. `app.drain_tasks().await` waits until the queued and running Tasks in the backlog have run, bounded by `EVENT_LIMIT`, without waiting for delayed submissions that are not yet due or for Cron; `app.perform(task).await` submits one Task and returns its outcome.

The `TestClock` from `app.clock()` does not change when Tasks and Cron run: the Task store decides what is due by its own clock (`unixepoch` inside SQL on SQLite, the database server time on PostgreSQL and MySQL), so after moving the clock forward a delayed submission does not run early and Cron does not catch up an occurrence. The store deliberately does not follow `TestClock`: due times, leases and retention are judged on the same store clock, so moving it forward would also expire the leases of running records and let them be claimed again, and the test would no longer behave like a deployment.

To test a Cron such as a nightly cleanup, trigger it with `trigger_cron`; to test what a delayed Task does, run it directly with `app.perform(task)` and assert its time through `run_at` in `submissions::<T>()`, which is recorded in app time, so after freezing and moving forward one day, `.at(..)` computed from `ctx.now()` in a handler and `.after(..)` both count from the moved time.

## Reference

- [SPEC's closed types and declarations](../../SPEC.md#71-封闭类型和声明): `#[task]` parameters and limits
- [SPEC section 7.2](../../SPEC.md#72-taskidhandle状态和结果): handles, states and results
- [Task storage protocol](../../../capabilities/task/STORAGE.md)
- [task-queues example](../../../examples/task-queues/README.md): priorities, queues, dead letters and named Cron
- [mailer example](../../../examples/mailer/README.md): transactional mail
