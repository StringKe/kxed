use super::command_service as service;
use crate::task::{
    CronReadError, CronScheduleId, CronSchedulePage, CronScheduleRow, MAX_CRON_SCHEDULE_PAGE,
    TaskPlugin, TaskRegistration, TaskService,
};
use kxed_core::command::{
    Cell, Command, MAX_PAGE_LIMIT, Output, Record, Table, assert_page_limits, empty_page,
    usage_error,
};
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::future::Future;

// 命令的页上限就是存储一页的上限，多出来的页存储会拒绝。
const _: () = assert!(MAX_CRON_SCHEDULE_PAGE == MAX_PAGE_LIMIT);
const _: () = assert_page_limits(64, 256);

const UNDECLARED_NOTE: &str = "schedules with status undeclared belong to a Task this binary no longer declares; they do not fire here";

#[derive(Command)]
#[command(
    name = "cron list",
    owners = [TaskPlugin],
    about = "List the Cron schedules that still fire and when each fires next, by id, one page at a time",
    long_about = "Schedules of every Task declaration are listed together in id order. A schedule whose Task this binary no longer declares is listed with status undeclared; --task accepts that stored name too. When the result ends with `next`, pass it as --after to read the following page."
)]
struct CronList {
    #[arg(
        long,
        help = "Only list schedules of this Task: a declaration name, an alias, or the name of a removed declaration"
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
        let read = async {
            match service
                .cron_schedule_page(self.task.as_deref(), self.after, self.limit)
                .await
            {
                Err(CronReadError::UnknownTask(name)) => Err(no_task_named(&name)),
                page => page.map_err(AppErr::from),
            }
        };
        let page = read_bounded(&service, read).await?;
        Ok(listed(page, self.after.is_some()).into())
    }
}

/// 写错的名字是用法错误并列出声明，与 `task list --name` 同一口径。
pub(super) fn no_task_named(name: &str) -> AppErr {
    let mut known: Vec<&str> = declared_names(&registry()).collect();
    known.sort_unstable();
    usage_error(format!(
        "no Task is named {name} and Task storage has no Cron schedule under that name; declared: {}",
        known.join(", ")
    ))
}

/// 未声明计划与有声明的计划在同一张表里按 id 排列，由 `status` 列区分。
pub(super) fn listed(page: CronSchedulePage, continued: bool) -> Table {
    let mut table = Table::new(["id", "name", "task", "status", "expression", "next_due"])
        .paged(page.next.map(|id| id.to_string()))
        .empty(empty_page("Cron schedules", continued));
    let mut undeclared = false;
    for row in page.rows {
        undeclared |= !row.declared;
        let status = if row.declared {
            "declared"
        } else {
            "undeclared"
        };
        table.push((
            row.info.id,
            Cell::opt(row.info.name),
            row.task,
            status,
            row.info.expression,
            row.info.next_due,
        ));
    }
    if undeclared {
        table = table.note(UNDECLARED_NOTE);
    }
    table
}

#[derive(Command)]
#[command(
    name = "cron run",
    owners = [TaskPlugin],
    about = "Submit one run of a schedule now without moving its next fire time",
    long_about = "The argument is a schedule id, <task>/<name> or a schedule name. An id reads that one schedule; <task>/<name> looks through the schedules of that Task only, and <task> may be the stored name of a removed declaration; a bare name looks through the schedules of every declared Task, so write <task>/<name> when schedules of different Tasks share a name."
)]
struct CronRun {
    #[arg(help = "Schedule id, <task>/<name> or schedule name")]
    schedule: String,
    #[arg(
        help = "Resolve the target schedule and preview what would run without enqueuing a task"
    )]
    dry_run: bool,
}

impl Command for CronRun {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let service = service(ctx)?;
        if self.dry_run {
            return preview_cron_run(&service, &self.schedule).await;
        }
        // 计划 id 直接按 id 读一条记录；只有名字才需要翻计划表。
        let id = match self.schedule.parse::<CronScheduleId>() {
            Ok(id) => id,
            Err(_) => {
                let owner = scope(&self.schedule, &registry());
                let found = read_bounded(&service, named(&service, owner, &self.schedule)).await?;
                pick(&found, &self.schedule)?
            }
        };
        let task = service.trigger_cron(id).await?;
        Ok(Record::new()
            .field("schedule", id)
            .field("task_id", task)
            .into())
    }
}

pub(super) async fn preview_cron_run(
    service: &TaskService,
    wanted: &str,
) -> Result<Output, AppErr> {
    let row = match wanted.parse::<CronScheduleId>() {
        Ok(id) => read_bounded(service, by_id(service, id)).await?,
        Err(_) => {
            let owner = scope(wanted, &registry());
            let found = read_bounded(service, named(service, owner, wanted)).await?;
            let id = pick(&found, wanted)?;
            found
                .into_iter()
                .find(|row| row.info.id == id)
                .ok_or_else(|| not_found(wanted))?
        }
    };
    Ok(cron_run_preview(row))
}

pub(super) fn cron_run_preview(row: CronScheduleRow) -> Output {
    Record::new()
        .field("dry_run", true)
        .field("would_run", true)
        .field("schedule", row.info.id)
        .field("name", Cell::opt(row.info.name))
        .field("task", row.task)
        .field("declared", row.declared)
        .field("expression", row.info.expression)
        .field("next_due", row.info.next_due)
        .note("dry-run: schedule was not triggered and no task was enqueued")
        .into()
}

async fn by_id(service: &TaskService, id: CronScheduleId) -> Result<CronScheduleRow, AppErr> {
    let mut after = None;
    loop {
        let page = service
            .cron_schedule_page(None, after, MAX_CRON_SCHEDULE_PAGE)
            .await?;
        if let Some(row) = page.rows.into_iter().find(|row| row.info.id == id) {
            return Ok(row);
        }
        after = page.next;
        if after.is_none() {
            return Err(not_found(&id.to_string()));
        }
    }
}

fn not_found(wanted: &str) -> AppErr {
    AppErr::new(
        StatusCode::NOT_FOUND,
        format!("no Cron schedule is named {wanted}; run `cron list` to see the schedules"),
    )
    .with_code("task_not_found")
}

fn registry() -> Vec<&'static TaskRegistration> {
    crate::task::validate_registry()
        .map(|tasks| tasks.iter().collect())
        .unwrap_or_default()
}

fn declared_names<'a>(
    registry: &'a [&'static TaskRegistration],
) -> impl Iterator<Item = &'static str> + 'a {
    registry.iter().map(|declaration| declaration.name)
}

/// 名字或别名所属的声明。
fn owner_of(name: &str, registry: &[&'static TaskRegistration]) -> Option<&'static str> {
    registry
        .iter()
        .find(|declaration| declaration.names().any(|(_, known)| known == name))
        .map(|declaration| declaration.name)
}

/// 跨声明读取的整体期限，与 `stat` 的 Cron 一段相同（`tasks.storage.startup_timeout`）：单页各有自己的期限，翻全部计划的页数没有上界。
async fn read_bounded<T>(
    service: &TaskService,
    read: impl Future<Output = Result<T, AppErr>>,
) -> Result<T, AppErr> {
    let deadline = service.settings().storage_startup_timeout;
    match tokio::time::timeout(deadline, read).await {
        Ok(read) => read,
        Err(_) => Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "reading Cron schedules from Task storage did not finish within {deadline:?} (tasks.storage.startup_timeout); `cron run <schedule id>` reads one schedule and `cron list --task <name>` reads one declaration"
            ),
        )),
    }
}

/// `<task>/<name>` 里的 task 是声明名或别名时只翻那一个声明，返回它的主名；否则翻全部计划。
pub(super) fn scope(wanted: &str, registry: &[&'static TaskRegistration]) -> Option<&'static str> {
    let (task, _) = wanted.split_once('/')?;
    owner_of(task, registry)
}

/// 裸名字只匹配有声明的计划；`<task>/<name>` 按 task 列匹配，task 可为未声明计划存储的名字。
pub(super) fn named_as(row: &CronScheduleRow, wanted: &str, owner: Option<&str>) -> bool {
    let name = row.info.name.as_deref();
    let qualified = wanted
        .split_once('/')
        .is_some_and(|(task, rest)| row.task == owner.unwrap_or(task) && name == Some(rest));
    qualified || (owner.is_none() && row.declared && name == Some(wanted))
}

/// 逐页翻 `owner` 的计划，`None` 时翻全部，只留下名字相符的那些。
async fn named(
    service: &TaskService,
    owner: Option<&'static str>,
    wanted: &str,
) -> Result<Vec<CronScheduleRow>, AppErr> {
    let mut found = Vec::new();
    let mut after = None;
    loop {
        let page = service
            .cron_schedule_page(owner, after, MAX_CRON_SCHEDULE_PAGE)
            .await?;
        let matching = page.rows.into_iter();
        found.extend(matching.filter(|row| named_as(row, wanted, owner)));
        after = page.next;
        if after.is_none() {
            return Ok(found);
        }
    }
}

/// 同名计划分属多个 Task 时要求写成 `<task>/<name>`。
pub(super) fn pick(found: &[CronScheduleRow], wanted: &str) -> Result<CronScheduleId, AppErr> {
    match found {
        [row] => Ok(row.info.id),
        [] => Err(AppErr::new(
            StatusCode::NOT_FOUND,
            format!("no Cron schedule is named {wanted}; run `cron list` to see the schedules"),
        )
        .with_code("task_not_found")),
        several => {
            let choices: Vec<String> = several
                .iter()
                .map(|row| {
                    format!(
                        "{}/{}",
                        row.task,
                        row.info.name.as_deref().unwrap_or_default()
                    )
                })
                .collect();
            Err(usage_error(format!(
                "Cron schedule name {wanted} is ambiguous; use one of: {}",
                choices.join(", ")
            )))
        }
    }
}
