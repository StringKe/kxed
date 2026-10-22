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

#[derive(Serialize, Deserialize)]
pub(crate) struct Heartbeat;

#[task]
impl NormalTask for Heartbeat {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        kxed::metrics::counter!("chat_heartbeats_total").increment(1);
        Ok(())
    }
}
```

`src/main.rs`:

```rust
mod jobs;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().cron("0/5 * * * * *", jobs::Heartbeat).run().await
}
```

Cron is one way to trigger a Task: every due occurrence creates a new Task that follows the same execution, retry and result path as `submit`. The framework does not compensate for failed occurrences automatically; a business that needs compensation deduplicates by occurrence itself.

`kxed::metrics` re-exports the metrics crate, and values recorded with `counter!`, `gauge!` and `histogram!` are appended after the framework's `/metrics` output automatically, with no exporter to configure.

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

A schedule can be written directly as a string, or passed as the result of `CronSchedule::parse(..)?`; the latter is needed only to set a catch-up or overlap policy. A wrong expression is reported with the same error by `config check` and at startup.

A schedule at a fixed time needs no expression: `CronSchedule::hourly_at(15)?` fires at minute 15 of every hour, `daily_at(9, 30)?` every day at 9:30, and `weekly_at(1, 8, 0)?` every Monday at 8:00, with weekdays numbered as in ISO 8601, 1 for Monday and 7 for Sunday. The three are the same schedules as the hand-written `"0 15 * * * *"`, `"0 30 9 * * *"` and `"0 0 8 * * MON"`, read in UTC; a minute, hour or weekday out of range returns `TriggerError::CronSyntax`. To fire on local time, write the expression below with a time zone.

Expressions accept 5, 6 or 7 fields. Five fields are `minute hour day month weekday`; six fields add seconds at the front; seven fields add the year at the end. `"0/5 * * * * *"` runs every 5 seconds.

Five-field weekdays follow crontab numbering, where 0 and 7 are Sunday, so `"0 9 * * 1-5"` is 9:00 UTC on weekdays. To schedule in local time, prefix a zone, for example `"CRON_TZ=Asia/Shanghai 0 9 * * 1-5"`, which does not drift by an hour across daylight saving changes.

A local time skipped when clocks spring forward does not fire that day, and a local time repeated when clocks fall back fires once. Day of month and day of week cannot both be restricted: `"0 0 1,15 * 1"` is rejected; when "or" is needed, schedule two plans.

Six and seven fields accept weekday names `SUN`-`SAT` only, for example `"0 0 9 * * MON-FRI"`, and a number returns `TriggerError::CronSyntax`: the same `1` means Monday in one form and Sunday in the other, so adding a seconds field cannot silently move the schedule to another day.

## Registering schedules and switches

`App::cron(schedule, task)` uses the Task's name as the schedule name. To run several schedules of the same Task type, name each one with `App::cron_named(name, schedule, task)`; a duplicate name under one Task type fails startup. A runnable version is in the [task-queues example](../../../examples/task-queues/README.md#声明).

Schedules are declared after every plugin is ready and before startup completes; on failure startup rolls back and `run()` returns an error naming the Task. The priority, retries and limits of every occurrence come from the Task's declaration.

Two switches decide whether this process schedules and whether it executes:

| Config key | Default | When turned off |
|---|---|---|
| `tasks.scheduling.enabled` | `true` | This process does not scan Cron; admitted records wait for a process with the capability |
| `tasks.execution.enabled` | `true` | This process does not claim Normal tasks or Map children |

Running this page in one process needs both switches on, one to create occurrences and one to execute Tasks. Capabilities and failure semantics are in [SPEC section 7.5](../../SPEC.md#75-trigger-和-cron-occurrence).

## Downtime backlog and overlap

The schedule cursor lives in Task storage. When the whole cluster comes back after a stop, the default runs only the last occurrence that fell due during the stop, whereas the Laravel scheduler runs none of the missed triggers; so the 5-second heartbeat fires once after a one-day stop. A schedule that must run every period declares a misfire policy on its `CronSchedule`:

| Form | After recovery |
|---|---|
| Default, `CronMisfire::Latest` | Merges the backlog into one run at the last due time |
| `.with_misfire(CronMisfire::CatchUp)` | Replays the whole backlog one by one |
| `.with_misfire(CronMisfire::Skip)` | Skips the whole backlog; fires as usual when no more than `tasks.cron.misfire_grace` late |

Schedules that only care about the latest run, such as heartbeats, cache refreshes or summary reports, keep the default. Billing or settlement schedules that must run every period write `CatchUp` explicitly and do not lose a period to downtime; since it replays one by one, an `App::cron` that declares `CatchUp` and fires more than 60 times in the next hour (more than once a minute on average) logs a warn at startup.

When the previous occurrence has not finished and the next one falls due, the default `CronOverlap::Allow` fires anyway. `.with_overlap(CronOverlap::Skip)` skips that due time, and `.with_overlap(CronOverlap::Queue)` holds the cursor and handles the backlog with the misfire policy once the previous one finishes.

An hourly reconciliation report that must cover every hour and waits for the previous run to finish:

```rust
App::new().cron(
    CronSchedule::parse("0 0 * * * *")?
        .with_misfire(CronMisfire::CatchUp)
        .with_overlap(CronOverlap::Queue),
    jobs::Report,
)
```

The policies are stored in the schedule template in storage, and every process sharing the store follows the same copy. Explicit in-memory mode accepts only the default policies, see [SPEC section 7.5](../../SPEC.md#75-trigger-和-cron-occurrence).

## Changing or cancelling a schedule

`App::cron` creates a named schedule whose id is derived from the Task name and the schedule name, independent of the content. After you change the expression or payload and redeploy, startup replaces the old schedule with the new one under the same id; when the content is unchanged nothing is written, so declaring on every startup is safe.

After you remove an `App::cron` line and redeploy, a process with scheduling capability cancels the schedule that line created when it starts; when the storage is briefly unavailable it retries a few times, and if that still fails it counts `kxed_task_cron_reconcile_failure_total` and keeps retrying in the background without holding up the start. Schedules created at runtime with `ctx.declare_cron` and `ctx.schedule_cron` take no part in this reconciliation.

Rolling releases and rollbacks need no extra configuration: `#[kxed::main]` records the build time as the generation of the schedules, so an old-version process that restarts during a rolling release has a lower generation and does not cancel or rewrite a schedule the new version just added, and after a rollback the new version's schedules stay. Set `tasks.cron.generation` only when, after a rollback, the old version's declarations must take effect again; see [SPEC section 7.5](../../SPEC.md#75-trigger-和-cron-occurrence).

When a reproducible build sets `SOURCE_DATE_EPOCH`, the generation comes from it, so make it increase with every release, for example the commit time `git log -1 --format=%ct`. A fixed value earlier than 2026 (such as the Nix default) is ignored and the compile time is used instead.

When two different binaries share one Task store and both compile in the same Task type, they cancel each other's schedules; give them different `tasks.storage.namespace` values.

`ctx.schedule_cron(schedule, task)` creates a content schedule whose id is derived from the content: calling it again with the same content gives the same schedule, changed content makes a different schedule, and the old one must be cancelled yourself.

`CronHandle` has `id()` and `cancel()`; like `TaskId`, `CronScheduleId` goes straight in and out of `Json` and `Path`. Without a handle, get it back with `ctx.lookup_cron::<T>(id)` and the saved id, written the same way as `ctx.lookup_task`; it takes the id text as well, and malformed text returns 400. `ctx.cron_schedules::<T>(after, limit)` lists the schedules that will still fire, paged by id. The example below cancels every content schedule of `Heartbeat`:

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
                ctx.lookup_cron::<jobs::Heartbeat>(schedule.id).await?.cancel().await?;
            }
        }
    }
}
```

Schedules can also be inspected and triggered without code: `./app cron list` lists the schedules in the shared storage with their next due time, marks schedules left by a removed declaration `undeclared`, and `--task <name>` narrows it to one Task, given its declaration name, an alias or the stored name of a removed declaration; `./app cron run <schedule>` submits one Task with the same input right away for the service processes to run, without moving the cursor, without counting as an occurrence and without applying the overlap policy. When schedules under different Tasks share a name, write `<task>/<name>`, or pass the schedule id. Both are [operations commands](09-commands.md) built into the binary.

## Reference

- [SPEC section 7.5](../../SPEC.md#75-trigger-和-cron-occurrence): the contract of triggers, occurrences, reconciliation and generations
- [task-queues example](../../../examples/task-queues/README.md#声明): two named schedules for one Task type
- [Background tasks](04-tasks.md): Task submission, retries and results
