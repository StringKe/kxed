# 定时任务

让调度器每 5 秒提交一次心跳任务。计数器放在任务执行函数里，便于从 `/metrics` 看出工作进程有没有实际运行它。

## 注册心跳任务

新建 `Cargo.toml`。

```toml
[package]
name = "guide-cron"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/jobs.rs`，定义一个每次执行把计数器加 1 的后台任务。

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

新建 `src/main.rs`。表达式的第一段是秒，`0/5` 表示从每分钟第 0 秒起，每隔 5 秒触发。触发时间与服务启动时刻无关。

```rust
mod jobs;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().cron("0/5 * * * * *", jobs::Heartbeat).run().await
}
```

## 验证

运行 `cargo run`，另开终端等待 7 秒后读取指标。

```bash exec
sleep 7
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_heartbeats_total'
```

下面的 `<n>` 应为正整数。首次读取时服务可能已经执行过多次心跳。

```text output
chat_heartbeats_total <n>
```

再等一个周期，读取同一进程的指标，计数应增加。若能打开 `/metrics` 却找不到这行，先确认服务已跨过一个触发时刻，再检查[排程和执行开关](#登记计划与开关)。多进程部署时读取实际执行心跳的工作进程。

## 表达式

计划可以直接传字符串，也可以用构造器生成。格式写错时，`config check` 和启动都会报错。

| 写法示例 | 触发时机与规则 |
|---|---|
| `"0 9 * * 1-5"` | 5 段（分 时 日 月 周）：工作日 9:00，周字段用数字（`0` 和 `7` 都代表周日） |
| `"0/5 * * * * *"` | 6 段（秒 分 时 日 月 周）：每 5 秒一次；6 段和 7 段的星期必须写 `SUN` 到 `SAT` 英文缩写 |
| `"CRON_TZ=Asia/Shanghai 0 9 * * 1-5"` | 带时区前缀：按北京时间排程；夏令时拨快跳过的时刻不补，拨回重复的时刻只跑一次 |
| `CronSchedule::daily_at(9, 30)?` | 固定时刻构造器（另有 `hourly_at(15)?`、`weekly_at(1, 8, 0)?`），按 UTC 计算，`1` 至 `7` 为周一到周日 |

同一条表达式不能同时限定几号和星期几。例如 `"0 0 1,15 * 1"` 会被拒绝。如果每月 1 日、15 日或每周一都要执行，可拆成两条具名计划。碰上 1 日也是周一，两条计划都能触发。每天只允许处理一次的业务还要按日期去重。

## 登记计划与开关

同一任务需要多套时间表时，用 `App::cron_named` 区分计划，见[日报和月报](../../examples/task-queues/README.md#声明)。排程决定谁往队列提交任务，执行决定谁领取任务。两个开关各自生效。

| 配置项 | 默认值 | 设为 `false` 后的效果 |
|---|---|---|
| `tasks.scheduling.enabled` | `true` | 本实例不扫描时间表，交由集群其他实例触发 |
| `tasks.execution.enabled` | `true` | 本实例不执行后台任务，仍可在开启排程时提交到期任务 |

## 停机积压与重叠

本例没有把进度写入外部存储。服务重启后计数器从头累计，不能据此判断停机期间漏了几次。换用[持久存储](../../crates/runtime/docs/TASK-STORAGE.md)后，要分别决定停机期间错过的任务如何补跑，以及上一轮未结束时如何处理下一轮。

| 策略写法 | 行为 |
|---|---|
| 默认 `CronMisfire::Latest` | 停机错过的多次触发合并成一次，恢复后只补跑最后一次 |
| `.with_misfire(CronMisfire::CatchUp)` | 把停机期间错过的每一次都逐个补跑（高频计划开启会在启动时打告警） |
| `.with_misfire(CronMisfire::Skip)` | 超过 `tasks.cron.misfire_grace` 宽限期的积压直接跳过 |
| 默认 `CronOverlap::Allow` | 上一次还没跑完也照常触发新任务 |
| `.with_overlap(CronOverlap::Skip)` | 上一次还在跑就跳过本次 |
| `.with_overlap(CronOverlap::Queue)` | 等上一次跑完后，再按积压策略补跑 |

心跳只关心最近一次执行，通常无需补齐停机期间的每一条。每小时对账则可组合 `CatchUp` 与 `Queue`，按各个应执行时刻确定对账区间，避免积压恢复时反复处理同一小时。若单次对账经常超过一小时，要先缩短处理时间，否则积压会继续扩大。

测试中调用 `app.clock().travel(..)` 后，用 `app.sync_cron_clock().await` 同步游标，再用 `app.drain_tasks().await` 等待完成。

## 临时暂停一条计划

只想暂停心跳时，先查计划 ID，用 `TaskService::pause_cron` 暂停，再查列表确认 `paused` 为 `true`。已提交的任务仍可执行，手动触发也仍然有效。内存计划仅影响本进程，持久计划的其他调度实例会在轮询时读到变更。

暂停不会自动到期。维护结束后调用 `resume_cron`，确认暂停标记清除，再核对下一轮执行记录。持久计划会按已选策略处理积压。

ID 格式不对会返回 `InvalidId`，找不到计划或计划已取消会返回 `NotFound`。实例没有调度资格时，恢复一条计划也不会让它开始扫描。见[暂停和恢复计划](../../crates/runtime/docs/TASK.md#暂停和恢复计划)及[进程角色](../reference/SPEC.md#103-配置派生能力)。

## 更换或取消计划

- `App::cron` 声明的计划在新进程启动时自动同步。回退时确认 `tasks.cron.generation`，旧代次无法覆盖新计划。
- `ctx.schedule_cron` 创建的计划要保留 `CronHandle` 以便取消，也可分页查找。

按 ID 取消时，先用 `ctx.lookup_cron::<jobs::Heartbeat>(id).await?` 取回句柄，再调用 `cancel().await?`。

用 `./app cron list` 查看计划。`./app cron run <schedule>` 会额外触发一次，后续照常排程。清理过期数据见[定期清理软删除行](../reference/AUDIT.md#定期清理软删除行)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 启动提示 Cron 表达式不合法 | 6 段带秒表达式里的星期写了数字，或同一条表达式同时指定了几号与星期几 | 6 段表达式星期改用 `MON` 到 `SUN` 缩写；日与周「满足其一」拆成两条 `cron_named` |
| 单测里 `clock().travel(..)` 后定时任务没跑 | 持久 Cron 游标需要先同步虚拟时钟偏移才会产出到期任务 | `travel` 后依次调用 `app.sync_cron_clock().await` 与 `app.drain_tasks().await` |
| 删掉 `ctx.schedule_cron` 代码后旧计划仍在触发 | 运行期动态创建的匿名计划存放在数据库中，不随发版自动清除 | 用 `ctx.cron_schedules::<T>` 查出匿名计划后调 `.cancel().await?` 清理 |

继续阅读 [TASK 第 5 节](../../crates/runtime/docs/TASK.md#5-trigger-和-cron-occurrence)、[task-queues 示例](../../examples/task-queues/README.md#声明)、[后台任务](10-tasks.md)。
