use super::{command_service as service, unknown_task};
use crate::{
    CronScheduleId, CronScheduleInfo, TaskDeclaration, TaskPlugin, TaskService,
    MAX_CRON_SCHEDULE_PAGE,
};
use kxed_core::command::{usage_error, Cell, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::future::Future;

// `--limit` 的范围写的是字面量，与存储的页上限对齐。
const _: () = assert!(MAX_CRON_SCHEDULE_PAGE == 256);

#[derive(Command)]
#[command(
    name = "cron list",
    plugin = TaskPlugin,
    about = "List the Cron schedules that still fire and when each fires next, by id, one page at a time",
    long_about = "Schedules of every Task declaration are listed together in id order. When the result ends with `next`, pass it as --after to read the following page."
)]
struct CronList {
    #[arg(
        long,
        help = "Only list schedules of this Task declaration (name or alias)"
    )]
    task: Option<String>,
    #[arg(long, default = 64, range = 1..=256, help = "Rows per page")]
    limit: usize,
    #[arg(
        long,
        value_name = "ID",
        help = "The next schedule id printed by the previous page"
    )]
    after: Option<CronScheduleId>,
}

impl Command for CronList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        let registry = registry();
        let declared: Vec<&'static str> = match self.task.as_deref() {
            Some(name) => vec![owner_of(name, &registry)
                .ok_or_else(|| unknown_task(name, identities(&registry)))?],
            None => identities(&registry).collect(),
        };
        let read = page(&service, &declared, self.after, self.limit);
        let (schedules, next) = within_deadline(&service, read).await?;
        let mut table = Table::new(["id", "name", "task", "expression", "next_due"])
            .paged(next.map(|id| id.to_string()))
            .empty("No Cron schedules.");
        for (task, info) in schedules {
            table.push((
                info.id,
                Cell::opt(info.name),
                task,
                info.expression,
                info.next_due,
            ));
        }
        Ok(table.into())
    }
}

#[derive(Command)]
#[command(
    name = "cron run",
    plugin = TaskPlugin,
    about = "Submit one run of a schedule now without moving its next fire time",
    long_about = "The argument is a schedule id, <task>/<name> or a schedule name. An id reads that one schedule; <task>/<name> looks through the schedules of that Task only; a bare name looks through the schedules of every Task, so write <task>/<name> when schedules of different Tasks share a name."
)]
struct CronRun {
    #[arg(help = "Schedule id, <task>/<name> or schedule name")]
    name: String,
}

impl Command for CronRun {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        // 计划 id 直接按 id 读一条记录；只有名字才需要翻计划表。
        let id = match self.name.parse::<CronScheduleId>() {
            Ok(id) => id,
            Err(_) => {
                let (declared, name) = scope(&self.name, &registry());
                let found = within_deadline(&service, named(&service, &declared, name)).await?;
                pick(&found, &self.name, name)?
            }
        };
        let task = service.trigger_cron(id).await?;
        Ok(Record::new()
            .field("schedule", id)
            .field("task_id", task)
            .into())
    }
}

fn registry() -> Vec<&'static TaskDeclaration> {
    crate::validate_registry()
        .map(|tasks| tasks.iter().collect())
        .unwrap_or_default()
}

fn identities<'a>(
    registry: &'a [&'static TaskDeclaration],
) -> impl Iterator<Item = &'static str> + 'a {
    registry.iter().map(|declaration| declaration.identity)
}

/// 名字或别名所属的声明。
fn owner_of(name: &str, registry: &[&'static TaskDeclaration]) -> Option<&'static str> {
    registry
        .iter()
        .find(|declaration| declaration.names().any(|(_, known)| known == name))
        .map(|declaration| declaration.identity)
}

/// 跨声明读取的整体期限，与 `stat` 的 Cron 一段相同（`tasks.storage.startup_timeout`）：
/// 单页各有自己的期限，声明数乘页数没有上界。
async fn within_deadline<T>(
    service: &TaskService,
    read: impl Future<Output = Result<T, AppErr>>,
) -> Result<T, AppErr> {
    let deadline = service.settings().storage_startup_deadline;
    match tokio::time::timeout(deadline, read).await {
        Ok(read) => read,
        Err(_) => Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("reading Cron schedules from Task storage did not finish within {deadline:?} (tasks.storage.startup_timeout); `cron run <schedule id>` reads one schedule and `cron list --task <name>` reads one declaration"),
        )),
    }
}

/// 各声明各读一页 id 大于 `after` 的计划再归并：计划 id 全局可比，一个游标就能跨声明续读。
async fn page(
    service: &TaskService,
    declared: &[&'static str],
    after: Option<CronScheduleId>,
    limit: usize,
) -> Result<
    (
        Vec<(&'static str, CronScheduleInfo)>,
        Option<CronScheduleId>,
    ),
    AppErr,
> {
    let mut rows = Vec::new();
    let mut more = false;
    for task in declared {
        let read = service.cron_schedules_named(task, after, limit).await?;
        more |= read.len() == limit;
        rows.extend(read.into_iter().map(|info| (*task, info)));
    }
    Ok(merged(rows, more, limit))
}

/// 按 id 取前 `limit` 条。`more` 是某个声明读满了一页：它后面可能还有，这时也给出游标，下一页可能为空。
pub(super) fn merged(
    mut rows: Vec<(&'static str, CronScheduleInfo)>,
    mut more: bool,
    limit: usize,
) -> (
    Vec<(&'static str, CronScheduleInfo)>,
    Option<CronScheduleId>,
) {
    rows.sort_by_key(|(_, info)| info.id);
    more |= rows.len() > limit;
    rows.truncate(limit);
    let next = rows.last().filter(|_| more).map(|(_, info)| info.id);
    (rows, next)
}

/// `<task>/<name>` 里的 task 是声明名或别名时只翻那一个声明；否则整段是计划名，翻全部声明。
pub(super) fn scope<'a>(
    wanted: &'a str,
    registry: &[&'static TaskDeclaration],
) -> (Vec<&'static str>, &'a str) {
    if let Some((task, name)) = wanted.split_once('/') {
        if let Some(owner) = owner_of(task, registry) {
            return (vec![owner], name);
        }
    }
    (identities(registry).collect(), wanted)
}

/// 逐页翻 `declared` 里各声明的计划，只留下名字相符的那些。
async fn named(
    service: &TaskService,
    declared: &[&'static str],
    name: &str,
) -> Result<Vec<(&'static str, CronScheduleId)>, AppErr> {
    let mut found = Vec::new();
    for task in declared {
        let mut after = None;
        loop {
            let page = service
                .cron_schedules_named(task, after, MAX_CRON_SCHEDULE_PAGE)
                .await?;
            let full = page.len() == MAX_CRON_SCHEDULE_PAGE;
            after = page.last().map(|info| info.id);
            let matching = page
                .into_iter()
                .filter(|info| info.name.as_deref() == Some(name));
            found.extend(matching.map(|info| (*task, info.id)));
            if !full {
                break;
            }
        }
    }
    Ok(found)
}

/// 同名计划分属多个 Task 时要求写成 `<task>/<name>`。
pub(super) fn pick(
    found: &[(&'static str, CronScheduleId)],
    wanted: &str,
    name: &str,
) -> Result<CronScheduleId, AppErr> {
    match found {
        [(_, id)] => Ok(*id),
        [] => Err(AppErr::not_found(format!(
            "no Cron schedule is named {wanted}; run `cron list` to see the schedules"
        ))
        .with_code("task_not_found")),
        several => {
            let choices: Vec<String> = several
                .iter()
                .map(|(task, _)| format!("{task}/{name}"))
                .collect();
            Err(usage_error(format!(
                "Cron schedule name {wanted} is ambiguous; use one of: {}",
                choices.join(", ")
            )))
        }
    }
}
