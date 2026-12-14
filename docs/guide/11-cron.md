# 定时任务

每 5 秒触发一次心跳任务，从 `/metrics` 查看计数变化。

## 注册心跳任务

新建 `Cargo.toml`。

```toml
[package]
name = "guide-cron"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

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

新建 `src/main.rs`，把 `Heartbeat` 绑到每 5 秒一次的计划上。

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

预期输出（`<n>` 随运行时长增加，至少为 `1`）：

```text output
chat_heartbeats_total <n>
```

再等 5 秒读取一次，计数应增加。

## 表达式

计划可以直接传字符串，也可以用构造器生成（格式写错会在 `config check` 和启动时报错）：

| 写法示例 | 触发时机与规则 |
|---|---|
| `"0 9 * * 1-5"` | 5 段（分 时 日 月 周）：工作日 9:00，周字段用数字（`0` 和 `7` 都代表周日） |
| `"0/5 * * * * *"` | 6 段（秒 分 时 日 月 周）：每 5 秒一次；6 段和 7 段的星期必须写 `SUN` 到 `SAT` 英文缩写 |
| `"CRON_TZ=Asia/Shanghai 0 9 * * 1-5"` | 带时区前缀：按北京时间排程；夏令时拨快跳过的时刻不补，拨回重复的时刻只跑一次 |
| `CronSchedule::daily_at(9, 30)?` | 固定时刻构造器（另有 `hourly_at(15)?`、`weekly_at(1, 8, 0)?`），按 UTC 计算，`1` 至 `7` 为周一到周日 |

同一条表达式不能同时限定几号和星期几。例如 `"0 0 1,15 * 1"` 会被拒绝。满足任一条件就执行时，拆成两条计划。

## 登记计划与开关

同一任务需要多套时间表时，用 `App::cron_named` 区分计划，见[日报和月报](../../examples/task-queues/README.md#声明)。
各实例可单独开关排程和执行。

| 配置项 | 默认值 | 设为 `false` 后的效果 |
|---|---|---|
| `tasks.scheduling.enabled` | `true` | 本实例不扫描时间表，交由集群其他实例触发 |
| `tasks.execution.enabled` | `true` | 本实例只接请求，不执行后台任务 |

## 停机积压与重叠

持久化存储支持停机补跑和重叠处理。

| 策略写法 | 行为 |
|---|---|
| 默认 `CronMisfire::Latest` | 停机错过的多次触发合并成一次，恢复后只补跑最后一次 |
| `.with_misfire(CronMisfire::CatchUp)` | 把停机期间错过的每一次都逐个补跑（高频计划开启会在启动时打告警） |
| `.with_misfire(CronMisfire::Skip)` | 超过 `tasks.cron.misfire_grace` 宽限期的积压直接跳过 |
| 默认 `CronOverlap::Allow` | 上一次还没跑完也照常触发新任务 |
| `.with_overlap(CronOverlap::Skip)` | 上一次还在跑就跳过本次 |
| `.with_overlap(CronOverlap::Queue)` | 等上一次跑完后，再按积压策略补跑 |

每小时对账且不能漏跑时，组合 `CatchUp` 与 `Queue`。测试中调用 `app.clock().travel(..)` 后，用 `app.sync_cron_clock().await` 同步游标，再用 `app.drain_tasks().await` 等待完成。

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
