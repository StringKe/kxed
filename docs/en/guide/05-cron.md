# Cron

This page runs a heartbeat Task every 5 seconds with Cron and writes the heartbeat count into `/metrics`.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-cron"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/jobs.rs`:

```rust
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

static HEARTBEATS: AtomicU64 = AtomicU64::new(0);

#[task]
pub(crate) struct Heartbeat;

impl NormalTask for Heartbeat {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        HEARTBEATS.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// Custom metrics are appended after the framework `/metrics` output, still in Prometheus text format.
pub(crate) fn render_metrics() -> String {
    format!(
        "# TYPE chat_heartbeats_total counter\nchat_heartbeats_total {}\n",
        HEARTBEATS.load(Ordering::Relaxed)
    )
}
```

`src/main.rs`:

```rust
mod jobs;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .cron(
            jobs::Heartbeat,
            CronSchedule::parse("0/5 * * * * *")?,
            TaskOptions::default(),
        )
        .metrics_renderer(jobs::render_metrics)
        .run()
        .await
}
```

Cron is the fourth Task trigger, not a separate mechanism: every due occurrence creates a new Task instance that follows exactly the same execution, retry and result path as `submit`. The framework does not compensate for failed occurrences automatically; a business that needs compensation decides it itself, using the occurrence as the idempotency key.

The `metrics_renderer` closure is called synchronously on an async worker for every scrape, and no timeout can preempt it: it should only read counters in memory, with no blocking I/O, database queries or long lock holds; otherwise a scrape occupies a worker that Fabric and other business handlers share, and everything slows down together.

## Verification

```bash exec
sleep 7
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_heartbeats_total'
```

Expected output (`<n>` is a count that grows with uptime and is at least `1`):

```text output
chat_heartbeats_total <n>
```

## Expressions

`CronSchedule::parse` accepts 5, 6 or 7 fields. Five fields are `minute hour day month weekday`; six fields add seconds at the front; seven fields add the year at the end. `"0/5 * * * * *"` runs every 5 seconds.

Five-field weekdays follow crontab numbering: 0 and 7 are Sunday and 1 is Monday, so `"0 9 * * 1-5"` is 9:00 UTC on weekdays. To schedule in local time, prefix a zone: `"CRON_TZ=Asia/Shanghai 0 9 * * 1-5"` is 9:00 Shanghai time on weekdays, and `"CRON_TZ=America/New_York 0 9 * * *"` stays at 9:00 New York time across daylight saving changes.

A local time skipped when clocks spring forward does not fire that day, and a local time repeated when clocks fall back fires once; keep plans that must run daily out of 01:00-03:00 local time. Day of month and day of week cannot both be restricted: `"0 0 1,15 * 1"` is rejected, because crontab combines them with "or" while the engine uses "and"; when "or" is needed, schedule two plans.

Six and seven fields accept weekday names `SUN`-`SAT` only, for example `"0 0 9 * * MON-FRI"`; a number makes `parse` return `TriggerError::CronSyntax`, because the same `1` is Monday in crontab and Sunday in six- and seven-field cron, so adding a seconds field to a five-field expression cannot silently move it to another day. In six and seven fields both restrictions combine with "and". The seven-field string returned by `normalized()` uses engine numbering for weekdays (1 is Sunday); read it back with `CronSchedule::parse_normalized`.

## Registering schedules and switches

`App::cron(task, schedule, options)` registers a schedule at assembly time, with the Task's `identity` as the schedule name. To run several schedules of the same Task type, name each one with `App::cron_named(name, task, schedule, options)`; names are 1..=256 bytes, the same limit as an identity, and a duplicate name under one Task type fails startup.

The name length and the Cron options are checked at registration: the options' priority must equal the priority the Task declares, and they cannot carry an absolute deadline or a cancellation token. The `KXED_CONFIG_CHECK=1` preflight and `start` report these errors with the same message, without waiting for startup. A runnable version with two named schedules for one Task type is in the [task-queues example](../../../examples/task-queues/README.md#声明).

The schedule is declared by name after every plugin is ready and before startup completes; on failure startup rolls back and `run()` returns an error naming the Task identity. Errors that need the storage to show up, such as a payload over the limit or unavailable storage, appear at this step.

Two switches decide whether this process schedules and whether it executes:

| Config key | Environment variable | Default | When turned off |
|---|---|---|---|
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | This process stops scanning durable Cron and claiming Map/MapReduce roots. Now, At, After and Cron can still be submitted; admitted records wait for a process with the matching capability |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | This process stops claiming Normal tasks and Map children. Other execution instances claim them from the same storage; with no executor for the moment, records stay in the database |

The two switches are independent. At and After for durable Normal tasks are claimed by execution instances by their due time in the database and do not depend on scheduling. Running this page's Cron at N=1 needs both switches on, one to create occurrences and one to execute Tasks. A standalone TaskPlugin without storage uses in-memory scheduling; its capability and failure semantics are in the [Task contract](../../SPEC.md).

## Downtime backlog and overlap

In durable mode the schedule cursor lives in the database. When the whole cluster, or every scheduling process, comes back after a stop, the default `CronMisfire::CatchUp` replays the backlog: every occurrence that fell due during the stop fires, at most 32 per schedule per round, until the cursor reaches the current time. The 5-second heartbeat above replays about 17280 times after a one-day stop. A schedule that should not replay declares a misfire policy on its `CronSchedule`:

| Spelling | After recovery |
|---|---|
| Default, `CronMisfire::CatchUp` | Replays every missed occurrence |
| `.with_misfire(CronMisfire::Latest)` | Merges the backlog into one run at the last due time |
| `.with_misfire(CronMisfire::Skip)` | Skips the backlog; the last due time still fires when it is no more than `tasks.cron.misfire_grace` (default 1 minute) late |

When the previous occurrence of a schedule has not finished and the next one falls due, the default `CronOverlap::Allow` fires anyway, so several processes may run different occurrences of one schedule at the same time. `.with_overlap(CronOverlap::Skip)` skips occurrences that fall due before the previous one finishes; `.with_overlap(CronOverlap::Queue)` holds the cursor and handles the backlog with the misfire policy once the previous one finishes.

The check reads the task state of the most recent occurrence of this incarnation; queued, running and waiting for a retry all count as unfinished. After `with_overlap` is added to an existing schedule, the new incarnation keeps the old cursor, and the first check cannot see an occurrence of the old incarnation that is still running, so the two may overlap once. For example `CronSchedule::parse("0 0 * * * *")?.with_misfire(CronMisfire::Latest).with_overlap(CronOverlap::Skip)` is an hourly report that replays only the latest hour after a stop and skips a run while the previous one is still going.

Both policies are stored in the schedule template in the database, and every process sharing the store follows the same copy. A policy is part of the schedule content: a named schedule that changes only its policy keeps its cursor and handles the backlog with the new policy; a content schedule with a different policy gets a different id. The serde form of `CronSchedule` carries only the expression, not the policies.

Explicit in-memory mode without storage accepts only the default policies and returns `TriggerError::CronPolicyNeedsStorage` for others; in-memory mode jumps to the current time when it falls more than 32 occurrences behind, see [SPEC section 7.5](../../SPEC.md#75-trigger-和-cron-occurrence).

## Changing or cancelling a schedule

Schedules have two kinds of id. `App::cron` and `TaskService::declare_cron(name, task, schedule, options)` create named schedules, whose id is derived from the Task's `identity`, `version` and the schedule name, independent of the content: after you change the expression, payload or options and redeploy, startup atomically replaces the old schedule with the new one under the same id, the old schedule stops firing, and there is no cancelled intermediate state; when the content is unchanged nothing is written, so declaring on every startup is safe.

The new schedule starts from the first trigger after the replacement, and occurrences the old expression had backlogged are not caught up. During a rolling deployment of old and new versions, the content declared by the most recently started process wins. A changed `version` is a separate schedule namespace: schedules of the old version are no longer scanned by any process, so they never fire.

Explicit in-memory mode without storage replaces by name as well, but its id is derived from the name together with the content: changed content gets a new id, and the old schedule with the same name is cancelled after the new one is published; with several processes, each keeps only the most recently declared schedule of a name.

After you remove an `App::cron` or `App::cron_named` line and redeploy, a process with scheduling capability cancels the schedule that line created when it starts. This startup reconciliation only touches named schedules created by `App::cron`; schedules created at runtime with `ctx.declare_cron` and `ctx.schedule_cron` are left alone, and admin commands and processes with `tasks.scheduling.enabled` turned off do not reconcile. If the storage is unavailable during reconciliation, it writes one warn and does not block startup; the next startup reconciles again. A cancelled named schedule is recreated on the next startup by an `App::cron` line that is still there.

During a rolling deployment an old-version process that restarts reconciles against its old declarations; to keep it from cancelling an `App::cron` the new version just added, raise the deployment setting `tasks.cron.generation` (environment variable `KXED__TASKS__CRON__GENERATION`) on every release, for example to the release number: a process of an older generation neither rewrites nor cancels schedules of a higher generation.

Rolling back to the previous artifact needs no rebuild: with the old generation, the schedules the new version declared keep firing unchanged and the old processes do not overwrite them with the old plans; to make the old declarations take effect again and retire the schedules the new version added, give the rolled-back processes a generation higher than the current one.

Without it the generation is 0 and within one generation the most recently started process wins, so after a release that adds an `App::cron`, check with `ctx.cron_schedules` in a service process that the new schedule is still there and roll the new-version processes once more if it is not, see [SPEC section 7.5](../../SPEC.md#75-trigger-和-cron-occurrence).

Reconciliation writes one warn carrying the current generation when it cancels schedules; the reference deployments only carry the placeholder generation `1`, and the release and rollback steps for each of them are in [EC2](../../../deploy/ec2/README.md), [Kubernetes](../../../deploy/k8s/README.md) and [Compose](../../../deploy/compose/README.md).

Reconciliation treats the `App::cron` lines of the starting process as the complete set: when two different binaries share one Task store and both compile in the same Task type, they cancel each other's schedules, so give them different `tasks.storage.namespace` values.

Explicit in-memory mode without storage does not reconcile: during a rolling deployment of several processes, an old process that is still running announces the removed schedule to the new processes and it keeps firing; after removing an `App::cron` line, start again only after every process has stopped, or list the schedules with `ctx.cron_schedules` in a service process and `cancel` each one through `ctx.lookup_schedule`. Admin commands do not join the cluster and cannot see these schedules.

`ctx.schedule_cron(task, schedule, options)` creates content schedules, whose id is derived from `identity`, `version`, the normalized expression, the payload and the options. Calling it again with the same content gives the same schedule; changed content makes a different schedule, the old one is still in the database and fires alongside the new one, so cancel it to stop it.

`CronHandle` has `id()` and `cancel()`; after a restart, when the old handle is gone, call `ctx.lookup_schedule::<T>(id)` with the saved id to get the handle back and then `cancel()`. After a named schedule is replaced, `cancel()` on a handle obtained before the replacement returns `Superseded`; to cancel the current schedule, call `ctx.declare_cron` or `ctx.lookup_schedule` again.

`ctx.cron_schedules::<T>(after, limit)` lists the schedules under `T`'s current declaration that will still fire, paged in ascending id order with `limit` in 1..=256; each row is a `CronScheduleInfo` with `id`, `name` (named schedules only), `expression` and `next_due`. Content schedules that `App::cron` created before it switched to named schedules are not cancelled automatically; find them with it, then `lookup_schedule` and `cancel()`. The example below walks the pages with the `after` cursor until a page comes back empty and cancels every content schedule of `Heartbeat`:

```rust
async fn cancel_stale_heartbeats(ctx: AppCtx) -> Result<(), AppErr> {
    let mut after = None;
    loop {
        let page = ctx.cron_schedules::<jobs::Heartbeat>(after, 256).await?;
        let Some(last) = page.last() else {
            return Ok(());
        };
        after = Some(last.id);
        for schedule in page {
            if schedule.name.is_none() {
                ctx.lookup_schedule::<jobs::Heartbeat>(schedule.id).await?.cancel().await?;
            }
        }
    }
}
```

## Reference

- [SPEC section 7.5](../../SPEC.md#75-trigger-和-cron-occurrence): trigger and occurrence contract
- [task-queues example](../../../examples/task-queues/README.md#声明): two named schedules for one Task type
- [Background tasks](04-tasks.md): Task submission, retries and results
