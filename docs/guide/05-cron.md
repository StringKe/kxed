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

/// 自定义指标追加在框架 `/metrics` 输出之后，格式仍是 Prometheus text。
pub(crate) fn render_metrics() -> String {
    format!(
        "# TYPE chat_heartbeats_total counter\nchat_heartbeats_total {}\n",
        HEARTBEATS.load(Ordering::Relaxed)
    )
}
```

`src/main.rs`：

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

Cron 是 Task 的第四种 trigger，不是另一套机制：每个到期的 occurrence 创建一个新的 Task instance，走与 `submit` 完全相同的执行、重试和结果路径。框架不为失败的 occurrence 自动补偿，需要补偿的业务用 occurrence 作为幂等键自己决定。

`metrics_renderer` 的闭包在每次抓取时于 async worker 上同步调用，没有超时可以抢占它：只读内存里的计数，不做阻塞 I/O、查库或长时间持锁，否则抓取会占住一条 worker，Fabric 与其他业务 handler 共用同一批 worker，一起变慢。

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

`CronSchedule::parse` 接受 5、6 或 7 个字段。5 字段是 `分 时 日 月 周`，6 字段在最前面多一个秒，7 字段在最后多一个年。`"0/5 * * * * *"` 是每 5 秒一次。

5 字段的星期沿用 crontab 编号：0 与 7 是周日，1 是周一，所以 `"0 9 * * 1-5"` 是工作日 UTC 9 点。按本地时间排程时在前面加时区：`"CRON_TZ=Asia/Shanghai 0 9 * * 1-5"` 是上海时间工作日 9 点，`"CRON_TZ=America/New_York 0 9 * * *"` 全年都是纽约当地 9 点，夏令时切换后不偏一小时。

夏令时拨快跳过的本地时刻当天不触发，拨回重复的本地时刻只触发一次；必须每天跑的计划避开当地 01:00-03:00。日与周不能同时受限，`"0 0 1,15 * 1"` 会被拒绝，因为 crontab 对这种组合取「或」，而引擎取「且」；需要「或」时排两个计划。

6 与 7 字段的星期只收 `SUN`-`SAT` 名称，例如 `"0 0 9 * * MON-FRI"`；写数字时 `parse` 返回 `TriggerError::CronSyntax`，因为同一个 `1` 在 crontab 里是周一、在 6 与 7 字段的 cron 写法里是周日，给 5 字段表达式补秒字段时不会静默换成另一天。6 与 7 字段的日与周同时受限时取「且」。`normalized()` 返回的 7 字段字符串里星期是引擎编号（1 是周日），读回时用 `CronSchedule::parse_normalized`。

## 登记计划与开关

`App::cron(task, schedule, options)` 在组装时登记计划，以 Task 的 `identity` 为计划名。同一个 Task 类型要排多个计划时用 `App::cron_named(name, task, schedule, options)` 给每个计划起名，名字 1..=256 字节，与 identity 的上限相同，同一 Task 类型下重名时启动失败。

登记时就判定名字长度与 Cron 选项：options 的优先级必须等于 Task 声明的优先级，不能带绝对 deadline 或取消令牌。这些错误由 `KXED_CONFIG_CHECK=1` 预检与 `start` 报出同一条，不必等到启动。一个 Task 类型登记两份命名计划的可运行写法见 [task-queues 示例](../../examples/task-queues/README.md#声明)。

计划在全部 plugin ready 之后、启动完成之前按名字声明，失败时启动回滚，`run()` 返回指名 Task identity 的错误。payload 超出上限、存储不可用这类要连上存储才知道的错误在这一步出现。

两个开关决定这个进程排不排、跑不跑：

| Config key | 环境变量 | 默认 | 关掉之后 |
|---|---|---|---|
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` | 本进程停止扫描持久 Cron 与领取 Map/MapReduce root。Now、At、After 和 Cron 仍可提交，已接纳记录等待具有相应资格的进程处理 |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` | 本进程停止领取 Normal 任务和 Map child。其他 execution 实例从同一存储领取；暂时没有执行者时记录保留在数据库中 |

两个开关相互独立。持久 Normal 的 At/After 由 execution 实例按数据库到期时间领取，不依赖 scheduling。N=1 运行本篇的 Cron 时，两项都需要开启，分别负责生成 occurrence 和执行 Task。未安装存储的独立 TaskPlugin 使用内存调度，其资格与失败语义见 [Task 合同](../SPEC.md)。

## 停机积压与重叠

持久模式的计划游标存在数据库里。整个集群停机或全部 scheduling 进程停摆后恢复时，缺省按 `CronMisfire::CatchUp` 补跑：停机期间到期的每个 occurrence 都会触发，每条计划每轮至多推进 32 个，直到追上当前时刻。上面每 5 秒一次的心跳停机一天后恢复会补跑约 17280 次。不需要补跑的计划在 `CronSchedule` 上声明 misfire 策略：

| 写法 | 恢复后 |
|---|---|
| 缺省，`CronMisfire::CatchUp` | 逐个补跑全部积压 |
| `.with_misfire(CronMisfire::Latest)` | 积压合并成一次，只触发最后一个到期时刻 |
| `.with_misfire(CronMisfire::Skip)` | 积压全部跳过；最后一个到期时刻落后不超过 `tasks.cron.misfire_grace`（默认 1 分钟）时照常触发 |

同一计划的上一次 occurrence 还没结束、下一次又到期时，缺省 `CronOverlap::Allow` 照常触发，多个进程可能同时执行同一计划的不同 occurrence。`.with_overlap(CronOverlap::Skip)` 在上一次结束前跳过到期的 occurrence；`.with_overlap(CronOverlap::Queue)` 让游标停住，上一次结束后再按 misfire 策略处理积压。

判定读这一代次最近一次 occurrence 的任务状态，排队、执行中与等待重试都算未结束。给已有计划加上 `with_overlap` 后，新代次沿用旧游标，第一次判定看不到旧代次仍在执行的 occurrence，可能与它重叠一次。例如 `CronSchedule::parse("0 0 * * * *")?.with_misfire(CronMisfire::Latest).with_overlap(CronOverlap::Skip)` 是每小时一次、停机后只补最近一次、上一次没跑完就跳过的报表。

两种策略记在数据库的计划模板里，共用存储的全部进程按同一份执行。策略是计划内容的一部分：命名计划只改策略时沿用原游标，积压按新策略处理；内容计划换策略得到另一个 id。`CronSchedule` 的 serde 形式只有表达式，不带策略。

未安装存储的显式内存模式只接受缺省策略，其他值返回 `TriggerError::CronPolicyNeedsStorage`；内存模式落后超过 32 个 occurrence 时直接跳到当前时刻，见 [SPEC 第 7.5 节](../SPEC.md#75-trigger-和-cron-occurrence)。

## 更换或取消计划

计划有两种 id。`App::cron` 与 `TaskService::declare_cron(name, task, schedule, options)` 建的是命名计划，id 由 Task 的 `identity`、`version` 与计划名派生，与内容无关：改了表达式、payload 或 options 后重新部署，启动时在同一个 id 上原子地把旧计划换成新计划，旧计划不再触发，也没有已取消的中间状态；内容没变时什么都不写，每次启动都声明一次是安全的。

新计划从替换时刻之后的首个触发点起算，旧计划按旧表达式积压的 occurrence 不再补跑。新旧版本滚动部署期间，以最后一次启动的进程声明的内容为准。改了 `version` 是另一个计划名空间：旧版本的计划不再被任何进程扫描，也就不会触发。

未安装存储的显式内存模式同样按名字替换，只是 id 由名字与内容共同派生：改了内容得到新 id，新计划发布之后同名的旧计划被取消；多进程时每个进程按声明时刻只保留同名计划里最新的一条。

删掉一行 `App::cron` 或 `App::cron_named` 后重新部署，启动时具备 scheduling 资格的进程取消这一行建过的计划。启动对账只处理 `App::cron` 建的命名计划，运行期 `ctx.declare_cron` 与 `ctx.schedule_cron` 建的计划不受影响；管理命令和关掉 `tasks.scheduling.enabled` 的进程不对账。对账时存储不可用只写一条 warn，不阻止启动，下次启动再对账。已取消的命名计划在下次启动时由仍然存在的 `App::cron` 重新建立。

滚动发布期间一个旧版本进程重启，会按旧声明对账；为了不让它取消新版本刚加的 `App::cron`，部署配置 `tasks.cron.generation`（环境变量 `KXED__TASKS__CRON__GENERATION`）每次发布递增，例如取发布序号：旧代次的进程不改写、不取消更高代次的计划。

回退到上一版产物不必重新构建：沿用旧代次回退时，新版本声明的计划保持原样继续触发，旧进程不会用旧计划覆盖它们；要让旧声明重新生效、撤掉新版本加的计划，给回退的进程配一个比当前更高的代次。

不设时代次为 0，同代次之间以最后启动的进程为准，这时发布新增 `App::cron` 后要在服务进程里用 `ctx.cron_schedules` 核对新计划还在，不在时把新版本进程再滚动重启一次，见 [SPEC 第 7.5 节](../SPEC.md#75-trigger-和-cron-occurrence)。

对账取消计划时写一条带当前代次的 warn；参考部署里的代次只是占位值 `1`，各部署方式的发布与回退步骤见 [EC2](../../deploy/ec2/README.md)、[Kubernetes](../../deploy/k8s/README.md) 与 [Compose](../../deploy/compose/README.md)。

对账以本进程登记的 `App::cron` 为全集：两个不同的 binary 共用一个 Task 存储且都编入了同一 Task 类型时，会互相取消对方的计划，给它们配不同的 `tasks.storage.namespace`。

未安装存储的显式内存模式不对账：多进程滚动发布时，仍在运行的旧进程会把删掉的计划宣告给新进程，计划继续触发；删掉 `App::cron` 后要在全部进程停掉之后再启动，或在服务进程里用 `ctx.cron_schedules` 列出后经 `ctx.lookup_schedule` 逐个 `cancel`。管理命令不加入集群，看不到这些计划。

`ctx.schedule_cron(task, schedule, options)` 建的是内容计划，id 由 `identity`、`version`、规范化后的表达式、payload 与 options 共同派生。同样内容再调一次得到同一个计划；改了内容就是另一个计划，旧计划仍在数据库里，和新计划一起触发，要停掉旧计划就取消它。

`CronHandle` 有 `id()` 与 `cancel()`；进程重启后手里没有旧 handle，就用保存下来的 id 调 `ctx.lookup_schedule::<T>(id)` 取回 handle 再 `cancel()`。命名计划被替换后，替换前拿到的 handle `cancel()` 返回 `Superseded`，要取消当前计划需重新 `ctx.declare_cron` 或 `ctx.lookup_schedule`。

`ctx.cron_schedules::<T>(after, limit)` 列出 `T` 当前声明下仍会触发的计划，按 id 升序分页，`limit` 取 1..=256，每行是 `CronScheduleInfo`：`id`、`name`（命名计划才有）、`expression` 与 `next_due`。`App::cron` 改为命名计划之前建的内容计划不会被自动取消，用它找出来再 `lookup_schedule` 加 `cancel()`。下面的例子按 `after` 游标逐页取到空页，取消 `Heartbeat` 的全部内容计划：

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

## 参考

- [SPEC 第 7.5 节](../SPEC.md#75-trigger-和-cron-occurrence)：trigger 与 occurrence 合同
- [task-queues 示例](../../examples/task-queues/README.md#声明)：同一 Task 类型的两份命名计划
- [后台任务](04-tasks.md)：Task 的提交、重试与结果
