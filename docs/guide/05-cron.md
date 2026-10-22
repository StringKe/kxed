# Cron

本篇用 Cron 每 5 秒跑一次心跳 Task，并把心跳次数写进 `/metrics`。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-cron"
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
pub(crate) struct Heartbeat;

#[task]
impl NormalTask for Heartbeat {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        kxed::metrics::counter!("chat_heartbeats_total").increment(1);
        Ok(())
    }
}
```

`src/main.rs`：

```rust
mod jobs;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().cron("0/5 * * * * *", jobs::Heartbeat).run().await
}
```

Cron 是 Task 的一种触发方式：每个到期的 occurrence 创建一个新的 Task，走与 `submit` 相同的执行、重试和结果路径。框架不为失败的 occurrence 自动补偿，需要补偿的业务自己按 occurrence 去重。

`kxed::metrics` 是 metrics crate 的再导出，`counter!`、`gauge!`、`histogram!` 记下的值自动追加在框架的 `/metrics` 输出之后，不需要配置 exporter。

## 验证

```bash exec
sleep 7
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_heartbeats_total'
```

预期输出（`<n>` 是计数，随运行时长增长，至少为 `1`）：

```text output
chat_heartbeats_total <n>
```

## 表达式

计划可以直接写字符串，也可以传 `CronSchedule::parse(..)?` 的结果，要设补跑或重叠策略时才需要后者。表达式写错时，`config check` 预检与启动报出同一条错误。

固定时刻的计划可以不写表达式：`CronSchedule::hourly_at(15)?` 是每小时第 15 分，`daily_at(9, 30)?` 是每天 9:30，`weekly_at(1, 8, 0)?` 是每周一 8:00，星期按 ISO 8601 编号，1 是周一，7 是周日。三者与手写的 `"0 15 * * * *"`、`"0 30 9 * * *"`、`"0 0 8 * * MON"` 是同一个计划，按 UTC 解释；分、时或星期越界时返回 `TriggerError::CronSyntax`。按本地时间触发时写下面的表达式加时区。

表达式接受 5、6 或 7 个字段。5 字段是 `分 时 日 月 周`，6 字段在最前面多一个秒，7 字段在最后多一个年。`"0/5 * * * * *"` 是每 5 秒一次。

5 字段的星期沿用 crontab 编号，0 与 7 是周日，所以 `"0 9 * * 1-5"` 是工作日 UTC 9 点。按本地时间排程时在前面加时区，例如 `"CRON_TZ=Asia/Shanghai 0 9 * * 1-5"`，夏令时切换后不偏一小时。

夏令时拨快跳过的本地时刻当天不触发，拨回重复的本地时刻只触发一次。日与周不能同时受限，`"0 0 1,15 * 1"` 会被拒绝，需要「或」时排两个计划。

6 与 7 字段的星期只收 `SUN`-`SAT` 名称，例如 `"0 0 9 * * MON-FRI"`，写数字时返回 `TriggerError::CronSyntax`：同一个 `1` 在两种写法里分别是周一和周日，这样补秒字段时不会静默换成另一天。

## 登记计划与开关

`App::cron(schedule, task)` 以 Task 的名字为计划名。同一个 Task 类型要排多个计划时用 `App::cron_named(name, schedule, task)` 给每个计划起名，同一 Task 类型下重名时启动失败。可运行写法见 [task-queues 示例](../../examples/task-queues/README.md#声明)。

计划在全部 plugin ready 之后、启动完成之前声明，失败时启动回滚，`run()` 返回指名 Task 的错误。每次 occurrence 的优先级、重试与上限都取 Task 的声明。

两个开关决定这个进程排不排、跑不跑：

| Config key | 默认 | 关掉之后 |
|---|---|---|
| `tasks.scheduling.enabled` | `true` | 本进程不扫描 Cron，已接纳的记录等待有资格的进程处理 |
| `tasks.execution.enabled` | `true` | 本进程不领取 Normal 任务与 Map child |

单进程运行本篇时两项都要开启，分别负责生成 occurrence 和执行 Task。资格与失败语义见 [SPEC 第 7.5 节](../SPEC.md#75-trigger-和-cron-occurrence)。

## 停机积压与重叠

计划游标存在 Task 存储里。整个集群停机后恢复时，缺省只补跑停机期间最后一个到期的 occurrence，Laravel 的 scheduler 不补跑停机期间错过的触发，kxed 缺省把它们合并成最后一次，每 5 秒一次的心跳停机一天后只触发一次。每一期都要跑的计划在 `CronSchedule` 上声明 misfire 策略：

| 写法 | 恢复后 |
|---|---|
| 缺省，`CronMisfire::Latest` | 积压合并成一次，只触发最后一个到期时刻 |
| `.with_misfire(CronMisfire::CatchUp)` | 逐个补跑全部积压 |
| `.with_misfire(CronMisfire::Skip)` | 积压全部跳过，落后不超过 `tasks.cron.misfire_grace` 时照常触发 |

心跳、刷新缓存、汇总报表这类只关心最近一次的计划用缺省值。账单、结算这类每一期都要跑的计划显式写 `CatchUp`，停机不会少跑一期；它会逐个补跑，所以接下来一小时内触发超过 60 次（平均每分钟多于一次）的 `App::cron` 声明 `CatchUp` 时，启动日志写一条 warn。

上一次 occurrence 还没结束、下一次又到期时，缺省 `CronOverlap::Allow` 照常触发。`.with_overlap(CronOverlap::Skip)` 跳过这次到期，`.with_overlap(CronOverlap::Queue)` 让游标停住，上一次结束后再按 misfire 策略处理积压。

下面是每小时一次、每一期都要出、上一次没跑完就等它结束的对账报表：

```rust
App::new().cron(
    CronSchedule::parse("0 0 * * * *")?
        .with_misfire(CronMisfire::CatchUp)
        .with_overlap(CronOverlap::Queue),
    jobs::Report,
)
```

策略记在存储的计划模板里，共用存储的进程按同一份执行。显式内存模式只接受缺省策略，见 [SPEC 第 7.5 节](../SPEC.md#75-trigger-和-cron-occurrence)。

## 更换或取消计划

`App::cron` 建的是命名计划，id 由 Task 名字与计划名派生，与内容无关。改了表达式或 payload 后重新部署，启动时在同一个 id 上把旧计划换成新计划；内容没变时什么都不写，每次启动都声明一次是安全的。

删掉一行 `App::cron` 后重新部署，启动时具备 scheduling 资格的进程取消这一行建过的计划；存储暂时不可用时先重试几次，仍失败就计入 `kxed_task_cron_reconcile_failure_total` 并在后台继续重试，不拦住启动。运行期用 `ctx.declare_cron` 与 `ctx.schedule_cron` 建的计划不参与这个对账。

滚动发布与回退不用额外配置：`#[kxed::main]` 把构建时刻记作计划的代次，旧版本进程在滚动发布中重启时代次更低，不会取消或改写新版本刚加的计划，回退到旧版本时新版本的计划也继续保留。只有回退后要让旧版本的声明重新生效时，才设 `tasks.cron.generation`，见 [SPEC 第 7.5 节](../SPEC.md#75-trigger-和-cron-occurrence)。

可复现构建设了 `SOURCE_DATE_EPOCH` 时代次取它，要让它随发布递增，例如取提交时间 `git log -1 --format=%ct`。早于 2026 年的固定值（如 Nix 的缺省值）会被忽略，改取编译时刻。

两个不同的 binary 共用一个 Task 存储且编入了同一 Task 类型时，会互相取消对方的计划，给它们配不同的 `tasks.storage.namespace`。

`ctx.schedule_cron(schedule, task)` 建的是内容计划，id 由内容派生：同样内容再调一次得到同一个计划，改了内容就是另一个计划，旧计划要自己取消。

`CronHandle` 有 `id()` 与 `cancel()`；`CronScheduleId` 与 `TaskId` 一样直接进出 `Json` 与 `Path`。手里没有 handle 时用保存下来的 id 调 `ctx.lookup_cron::<T>(id)` 取回，写法与 `ctx.lookup_task` 相同，也收 id 文本，文本不合法返回 400。`ctx.cron_schedules::<T>(after, limit)` 按 id 分页列出仍会触发的计划，下面的例子取消 `Heartbeat` 的全部内容计划：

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

不写代码也能查看与触发计划：`./app cron list` 列出共享存储里的计划与下次触发时刻，声明已删除的 Task 留下的计划标为 `undeclared`，`--task <name>` 只看一个 Task，名字可以是声明名、别名或遗留计划存下的名字；`./app cron run <schedule>` 立即提交一条同样输入的 Task，由服务进程执行，不推进游标、不算一次 occurrence，也不受重叠策略约束。不同 Task 下有同名计划时写成 `<task>/<name>`，也可以直接给计划 id。两条命令属于 binary 自带的[运维命令](09-commands.md)。

## 参考

- [SPEC 第 7.5 节](../SPEC.md#75-trigger-和-cron-occurrence)：trigger、occurrence、对账与代次的合同
- [task-queues 示例](../../examples/task-queues/README.md#声明)：同一 Task 类型的两份命名计划
- [后台任务](04-tasks.md)：Task 的提交、重试与结果
