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

`src/main.rs`:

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

Task is the only background work model in kxed: immediate, scheduled, delayed, periodic and distributed computation all go through it. It is declared with `#[task]` on a non-generic struct. Every parameter can be omitted; the shortest form is `#[task] struct SendEmail { .. }`, a normal Task whose output is `()` and whose error is `AppErr`.

**Declaring is registering.** `#[task]` generates a `TaskSpec` implementation and submits a `TaskDeclaration` into inventory; at startup `TaskPlugin` registers every declaration from inventory into `TaskService`. `App` has no Task registration call and needs none.

Once the first Task declaration exists, `cargo run` creates the default Task storage file `kxed-tasks.sqlite` and its `-wal` and `-shm` files in the working directory; add `kxed-tasks.sqlite*` to `.gitignore`. An application without any Task declaration does not open Task storage.

This example uses the default durable assembly: a successful submission means the database has confirmed admission, not that the handler has finished. `tasks.storage.url` and `tasks.storage.namespace` name the data source, and instances sharing a work queue use the same values; the default is a SQLite file in the process working directory, and the backend never changes with the number of processes.

Normal, Map, MapReduce, delayed and Cron tasks use the same API, and a restart recovers unfinished tasks, graph state and schedule cursors, see the [Task storage protocol](../../../capabilities/task/STORAGE.md). Business side effects still need stable business keys for idempotency.

## Verification

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"one two three"}' http://127.0.0.1:8080/digest; echo
```

Expected output:

```text output
{"words":3}
```

## Declaration parameters and renames

The parameters of `#[task]` (`mode`, `error`, `output`, `child`, the limits, `identity`, `aliases`, `dead_letter`, `priority`, `queue`, `retry`) and their defaults are in [SPEC's closed types and declarations](../../SPEC.md#71-封闭类型和声明). `#[task]` adds the serde derives automatically, so `#[derive(Serialize, Deserialize)]` is not needed.

Durable records find their handler by the declared `identity`. Renaming the type or crate of a Task already in production takes three steps: pin its persistent identity with `identity = ".."`, put the old name from the check report into `aliases`, and after the release replay the records that went to the dead letters during the rename with `requeue_dead`. The defaults, the matching order and the table for every kind of declaration are in [SPEC's cross-process names and renames](../../SPEC.md#712-跨进程名字与改名).

## Submission and results

Submissions can start from any context through the extension trait `AppCtxTasks`, which the prelude imports anonymously (its methods are available; the named path is `kxed::AppCtxTasks`):

| Method | Trigger | Returns |
|---|---|---|
| `ctx.submit(task, options)` | Immediate | `Result<TaskHandle<T>, TaskSubmitError>` |
| `ctx.submit_at(task, when, options)` | Absolute time `SystemTime` | Same as above |
| `ctx.submit_after(task, delay, options)` | Relative delay `Duration`; `Duration::ZERO` is an error | Same as above |
| `ctx.schedule_cron(task, schedule, options)` | Periodic | `Result<CronHandle<T>, CronScheduleError>` |
| `ctx.submit_in(&conn, task, trigger, options)` | Admitted inside the caller's sea-orm connection or transaction; always available through the `kxed` facade, and when depending on `kxed-task` directly it needs one SQL storage feature (`storage-sqlite`, `storage-postgres` or `storage-mysql`) | Same as `submit` |

After `use kxed::prelude::*`, `AppCtx`, `Ws`, `Tcp`, `Udp`, `ResidentCtx` and the three Task contexts `TaskCtx`, `MapCtx` and `ReduceCtx` can all call `submit`, `submit_at`, `submit_after`, `schedule_cron`, `emit`, `resident`, `push` and `broadcast` directly.

The exception is the default per-process subscriber `#[on(E)]`: calling `submit`, `submit_at`, `submit_after` or `schedule_cron` inside it returns `ForbiddenOrigin` (500 `task_forbidden_origin`); `#[on(E, once)]` and `#[on(E, durable)]` are not restricted, see [Event subscriptions](07-events.md). Task contexts are passed to handlers by reference, for example publishing an Event from a Task:

```rust
impl NormalTask for Heartbeat {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        ctx.emit(HeartbeatBeat { origin: format!("{:?}", ctx.origin()) })?;
        Ok(())
    }
}
```

In tests, `Running::app()` gives a `&AppCtx`; call `.clone()` when ownership is needed. `MapCtx` produces children with `emit_child(key, child)` and `emit_children`; `emit` always publishes an Event. The prelude imports these extension traits anonymously; the named paths such as `kxed::AppCtxTasks` remain available. Without `TaskPlugin`, before the startup barrier or after drain, submissions return `TaskSubmitError::Closed`.

Task handlers read services provided by business plugins through `ctx.require_state::<YourService>()?`, the same spelling as in an HTTP handler and in `ResidentCtx`, and typed config through `ctx.app().config::<YourConfig>()`; Map and Reduce work the same way. These dependencies come from the process that actually executes the task: after adding instances, each instance uses its own connection pool and service, and business handlers need no change.

A Task does not inherit the HTTP request or the authorized identity; business identifiers such as tenants and accounts go into the task input and are validated and used by the handler. The audit actor travels with the task: a Task submitted in an HTTP handler runs as the submitter, `current_actor()` and `ctx.actor()` inside the handler both return the submitter, and audit columns record it; Cron occurrences run as `cron`, and submissions without an actor scope run as `system`.

In `otel` builds the Task record also carries the trace context of the submission, and the executing `task.run` span belongs to the same trace as the submitting request.

Every `submit` method takes the options as a required argument, so the call site shows whether this submission carries an idempotency key, a retry policy or a time limit; there is no shorter form. When nothing needs changing, submit with `TaskOptions::default()`: its result limit follows the declared `max_result` of the Task, so the call site does not repeat that number.

Append `with_max_result(bytes)` only when this submission must tighten the result limit below the declaration; the argument must be at least `64` and at most the declared `max_result`, and an out-of-range value returns `TaskOptionsError` at submission. The other optional settings are chained the same way: `with_timeout`, `with_deadline` (mutually exclusive with the former), `with_retry`, `with_idempotency_key`, `with_cancellation`, `with_affinity`, `with_priority`.

`TaskHandle<T>` has four methods: `id()` returns the opaque `TaskId`, `status().await` returns a `TaskStatus`, `result().await` waits for the final state and returns `Arc<TaskOutcome<T::Output, T::Error>>`, and `cancel().await` requests cancellation. Dropping a handle does not cancel the Task.

| `TaskStatus` | Meaning |
|---|---|
| `Scheduled`, `Queued`, `Running`, `Mapping`, `WaitingChildren`, `Reducing` | Not final |
| `Succeeded`, `Failed`, `Cancelled`, `DeadlineExceeded`, `Lost`, `Dead` | Final; `is_terminal()` is true |

The variants of `TaskOutcome` match the final states: `Succeeded(O)`, `Failed(TaskFailure<E>)`, `Cancelled`, `DeadlineExceeded`, `Lost`. `Dead` is the failure final state of a `dead_letter` declaration; `TaskHandle::status()` reads `Dead` while the result is still `TaskOutcome::Failed`.

`TaskFailure::Business(E)` is the `Err` returned by the handler itself; the other variants are timeout, panic, codec, oversized result, retries exhausted, certainly not executed (`NotExecuted`), unknown result (`Indeterminate`), unreadable record (`Unreadable`) and no available executor. `TaskFailure::business_error()` extracts the business error from `Business`, `Map`, `Reduce` and `RetryExhausted`.

## Retries and error classes

Pick the form by what you want:

| You want | Write |
|---|---|
| A failure ends the Task, no retries | Nothing; this is the default |
| Business errors and 500s are retried too, and what is left goes to a person (sending mail, calling an external API) | Declare `#[task(dead_letter, retry = "at_least_once")]` and give every submission `with_idempotency_key`; the error type is the default `AppErr` or a `#[derive(kxed::CallFailure)]` enum (any other type fails to compile), and 4xx and `Settled` errors are not retried and go straight to the dead letters |
| Retry only attempts that certainly did not run, or choose your own count and interval | `with_retry(RetryPolicy::fixed(..))` or `exponential(..)` at submission, plus `with_retryable_failures(&[..])` as needed |

The details follow; the full map of the class names is in the [glossary's failure classification table](../../GLOSSARY.md#失败分类).

There are no retries by default. `#[task(retry = "at_least_once")]` makes `RetryPolicy::at_least_once()` the default policy of that Task: 10 attempts with exponential backoff from 500ms, opting into `RetryableFailure::AT_LEAST_ONCE`, the same preset as durable subscriptions.

Submissions and Cron occurrences that do not call `with_retry` use the declared policy; `with_retry` overrides it, and passing `RetryPolicy::none()` turns retries off. Map and MapReduce children use the retry policy in effect for the root and ignore the `retry` declared on the child type.

`RetryPolicy::fixed(max_attempts, backoff)` and `RetryPolicy::exponential(max_attempts, initial)` by default retry only attempts that certainly never ran the handler; classes that may already have produced side effects must be opted in with `with_retryable_failures(&[..])`, and the set passed in replaces the default set entirely.

`exponential` waits `initial × 2^(n-1)` before the n-th retry, capped at 1 hour; both policies add up to 25% jitter. Like the `with_*` methods of `TaskOptions`, the `RetryPolicy` constructors return the value directly, and out-of-range attempts, backoff and attempt timeouts are reported as `TaskOptionsError` by `validate` and at submission.

| `RetryableFailure` | Meaning | Default for `fixed` and `exponential` |
|---|---|---|
| `NotExecuted` | The affinity target refused, shut down, or the request was never delivered; the handler certainly did not run | Retried |
| `Indeterminate` | The request reached the remote side but the result is unknown; the handler may have run | Not retried |
| `AttemptTimeout` | The local attempt deadline expired; the handler may have produced side effects | Not retried |
| `Business` | The handler returned `Err(E)` | Not retried |
| `Panic` | The handler panicked | Not retried |
| `Codec` | Encoding or decoding the input or result failed | Not retried |

Opting into any class other than `NotExecuted` with `max_attempts > 1` also requires `with_idempotency_key`, or `TaskOptions` validation fails; the same holds for a policy written on the declaration, and the submission returns `RetryRequiresIdempotency`.

Once `Business` is opted in, `NormalTask::should_retry(&error)` decides which business errors are retried; returning `false` marks an error as permanent, and the outcome is `TaskFailure::Business` rather than `RetryExhausted`.

The default calls the same decision as [durable subscriptions](07-events.md), `CallFailure::retry_class()`: for the default `AppErr` and `#[derive(CallFailure)]` error enums, `Settled` errors (4xx, business rejections) are not retried, while 503, 502, 504, framework errors with a retry class and unclassified 500s (`AppErr::internal`, including one wrapped in a `transparent` variant) are retried.

A Task declaring `retry = "at_least_once"` requires the retried error type to implement `CallFailure` just like a durable subscription (for `map` and `map_reduce` that is the child's error type), otherwise it does not compile. When only the submission opts `Business` in with `with_retry`, the macro cannot see the policy and error types that do not implement `CallFailure` are always retried, so add `#[derive(kxed::CallFailure)]` when a Task must tell a rejection from a transient failure.

Override `should_retry` to change the decision and fall back to `error.retry_class() != FailureClass::Settled` for the remaining cases; what `class()`, `retry_class()` and `may_have_executed()` each answer, and how the two retry gates and the same-named variants line up, is listed in the [glossary's failure classification table](../../GLOSSARY.md#失败分类).

## Errors from submitting and reading results

The errors of submission (`submit` and friends), `status()`, `result()`, `cancel()` and `TaskService::lookup` all convert to `AppErr`, so handlers can use `?` directly. Status codes are split by whether a retry could run the work twice; the rules are shared with other capabilities and summarized in [SPEC's cross-capability calls at a glance](../../SPEC.md#121-跨能力调用一览):

| Status | code | Meaning |
|---|---|---|
| 503 with `Retry-After: 1` | `task_closed`, `task_no_executor`, `task_admission_timeout`, `task_results_full`, `task_storage_unavailable`, `task_storage_overloaded`, `task_owner_unavailable` | Certainly not written or not executed; the client can back off and retry |
| 504 | `commit_unknown`, with an extra `task_id` in the response (`schedule_id` for Cron) | The storage commit outcome is unknown and the Task may have been admitted. The client queries by `task_id` instead of resubmitting directly |
| 504 | `task_timeout` | A control operation timed out and may have taken effect |
| 413 | `task_too_large` | The input or the declared result exceeds the configured limit |
| 400 | `task_invalid_trigger`, `task_invalid_page`, `task_invalid_key`, `task_invalid_idempotency_key`, `task_invalid_affinity_key`, `task_invalid_deadline`, `task_invalid_id` | The trigger, page parameters, key, idempotency key, affinity key, deadline or id text supplied by the request is invalid; `IdempotencyKey::new`, `CronSchedule::parse`, `TaskId::from_str` and friends can use `?` directly in a handler |
| 409 | `task_idempotency_conflict`, `task_cancelled` | The idempotency key is taken by a submission with different content, or the submission was cancelled beforehand |
| 404 | `task_not_found` | The id never existed, the record was reclaimed, or the type or version does not match the declaration |
| 410 | `task_result_expired` | The final result is past `tasks.results.ttl` while the record is still within its grace period |
| 500 | `task_internal` | Internal errors such as storage corruption, codec failures or option values fixed in code; the body is fixed to `internal error` and the original text only goes to the log |
| 500 | `task_forbidden_origin` | A Task or Cron schedule was submitted inside a per-process subscriber `#[on(E)]`; move it to `#[on(E, once)]`, `#[on(E, durable)]` or the emitting side |

To let clients retry submissions safely, take a stable idempotency key from the request (for example the `Idempotency-Key` header) and put it into `with_idempotency_key`; repeated submissions with the same key get back the same `TaskId`.

`status()` does not block and returns a snapshot of the current state; `result()` waits until the final state. Calling `status()` right after submission usually gives `Queued` or `Running`; use `TaskStatus::is_terminal()` to check whether it has finished. To let the HTTP request return immediately and the caller come back later, give the caller `handle.id()` and later call `lookup::<T>(id)` on `TaskService` to get a typed handle again.

## Dead letters, priorities and queues

A Task whose failures need manual handling declares `dead_letter`. Exhausted retries, non-retryable business errors, panics, attempt timeouts, codec failures and loss after exhausted takeovers all put it into `Dead`, kept for `tasks.dead_letter_retention` (default `7d`); `Cancelled` and `DeadlineExceeded` do not become dead letters. The operations entry points are on `TaskService`:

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

`dead_letters` pages by the time of dead-lettering; `identity` filters one kind of declaration, `limit` takes 1..=256 (default 64), and `next` is the cursor of the next page. `requeue_dead(id)` atomically deletes the dead letter and admits a new `TaskId` with the same declaration, input, idempotency key and priority, with attempts starting from 0 and without the original deadline; the old id reads as not found afterwards.

`purge_dead(ids)` expires up to 256 dead letters immediately, and terminal-record reclamation deletes them. In-memory mode has no dead letters, and a `dead_letter` declaration fails to register in in-memory mode. For the full version that wraps these three methods in token-protected operations HTTP routes, see the [task-queues example](../../../examples/task-queues/README.md); the one-off command form is in [Admin commands](09-commands.md).

`TaskService::backlog()` counts the backlog: the unfinished records in the shared storage per declaration (identity and version) and per state, the same answer on every process. The whole count is bounded by `tasks.storage.startup_timeout` and returns `TaskControlError::Timeout` when it runs over; in-memory mode returns an empty list. The `kxed_task_*` metrics only cover the local process, so use this for the cluster backlog. The operations routes of the task-queues example include it as well.

Priority is declared with `#[task(priority = "high")]` and overridden per submission with `TaskOptions::default().with_priority(kxed::TaskPriority::Low)`; the override is not part of the idempotency fingerprint. Within one queue, higher priority is claimed and run first, and equal priorities go by due time; sustained high-priority traffic keeps low priority waiting, so use queues when isolation is needed. Cron occurrences use the declared priority, and `schedule_cron` returns `TaskOptionsError::CronPriority` when its options give a different priority.

A queue isolates the concurrency of one kind of Task from other Tasks, for example so that report exports cannot take every execution slot:

```toml
[queues.reports]
concurrency = 2
```

This goes into `config/tasks.toml`, and the declaration writes `#[task(queue = "reports")]`. Tasks in the same queue run at most `concurrency` at a time on each process (including inbound remote executions), and other queues keep running when its slots are used up. A process with `consume = false` does not claim this queue from storage, while local submissions are still bound by its concurrency.

The environment variable form is `KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2`: the variable name is upper case and the whole key is lowercased on load, so a queue name with upper-case letters or `.` can only be configured in a file, and one with `-` only through Compose or Kubernetes env entries; see the `tasks.queues.<name>.concurrency` row in the [configuration reference](../../CONFIGURATION.md). Declaring a queue that is not configured makes `TaskPlugin` refuse to start during registration.

## Sending transactional mail

The framework ships no mail client; receipts and notifications are sent by the application with a mature SMTP library (for example lettre) or a mail service SDK, see the scope in [SPEC section 1.1](../../SPEC.md#11-能力边界). Prefer sending from a `#[on(E, durable)]` subscriber: a durable subscription is itself a durable Task with built-in exponential backoff retries (10 attempts, starting at 500ms) that opt in `Business`; failures are routed by `retry_class()`, and exhausted or non-retryable deliveries go to the dead letters.

An SMTP 4xx reply means the server did not take the message, so it returns 503 (`NotExecuted`) and is retried with backoff; a dropped connection or an interrupted read or write may come after the server took the message, so it returns 502 `mail_interrupted` (`Indeterminate`), is also retried with backoff, and the fixed `Message-ID` lets the receiving side recognize the duplicate; an invalid address or a permanent rejection by the server (5xx replies) returns a 4xx, which is `Settled` and goes straight to the dead letters without another send.

Build the mail client in main and put it into AppState with `App::provide(mailer)`. The complete compiled version lives in the [mailer example](../../../examples/mailer/README.md): `send_receipt` in `src/mail.rs` sends the receipt with lettre 0.11 and maps the SMTP result to `AppErr` by the rules above, and `src/tests.rs` runs a minimal SMTP server to verify four outcomes: accepted, permanently rejected, temporarily rejected with 4xx, and disconnected after DATA. This page's project does not use lettre.

When mail goes through a durable subscription, the `#[on(OrderPaid, durable)]` handler takes the mailer from `ctx` and calls `send_receipt`, and the publisher sends `OrderPaid` with `emit_durable`; the rules for subscriptions and `emit_durable` are in [Event subscriptions](07-events.md), and the complete code is `src/paid.rs` in the mailer example.

To resend safely after `CommitUnknown`, the publisher uses `emit_durable_with_key(IdempotencyKey::new(format!("order:{customer}:{order_id}"))?, OrderPaid { .. })`, and resending the same order for the same user does not deliver twice.

At least once means a message the SMTP server accepted can be sent again when the acknowledgement is lost on the way back; SMTP has no idempotency key, so build a fixed `Message-ID` from `ctx.durable_delivery_key()` and the receiving side can recognize the duplicate. When duplicates are not acceptable, record the sent state by order number in the business database and check it before sending; when the mail service API supports an idempotency key, pass the order number. `src/paid.rs` in the mailer example uses this form: `POST /orders/{order}/paid` publishes the event, and the tests verify that the receipt is sent by the subscriber with a `Message-ID` taken from the delivery key.

Mail can also be sent from a Normal Task, but a Normal Task neither retries nor dead-letters by default: a single SMTP 503 settles as `Failed(Business)` and the mail is never sent.

To get the same outcomes as the durable subscription, declare `#[task(dead_letter, retry = "at_least_once")]`: `at_least_once` is the same preset as the durable delivery (10 attempts with exponential backoff from 500ms, opting in `NotExecuted`, `Indeterminate`, `AttemptTimeout`, `Business` and `Panic`; only `Codec` is not retried), and both are updated together when the framework adds a class.

It opts in classes that may already have run, so every submission needs `with_idempotency_key`, otherwise it returns `RetryRequiresIdempotency`. When a submission instead chooses only part of the set with `with_retryable_failures`, without `Indeterminate` an attempt handed to another process at N>1 whose result is unknown settles directly as `Failed(Indeterminate)`, and without `Panic` one handler panic ends the Task; the durable subscription retries with backoff in both cases.

`run` calls the same `send_receipt`: errors returning 503 or 502 are retried by `retry_class()`, and a 4xx goes to the dead letters on the first attempt. `POST /orders/{order}/receipt` in the mailer example is this alternative: `SendReceipt` declares `dead_letter` and `retry = "at_least_once"`, and `queue_receipt` only adds the idempotency key, made of the JWT subject plus the order number. On both paths the recipient comes from the `email` claim of the JWT, never from the request body, otherwise any client could make the service send mail to any address.

## Reference

- [SPEC's closed types and declarations](../../SPEC.md#71-封闭类型和声明): `#[task]` parameters and limits
- [Task storage protocol](../../../capabilities/task/STORAGE.md)
- [task-queues example](../../../examples/task-queues/README.md): priorities, queues, dead letters and named Cron
- [mailer example](../../../examples/mailer/README.md): transactional mail
