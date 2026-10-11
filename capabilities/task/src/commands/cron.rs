use super::{command_service as service, unknown_task};
use crate::{
    CronScheduleId, CronScheduleInfo, CronTriggerError, TaskPlugin, TaskService,
    MAX_CRON_SCHEDULE_PAGE,
};
use kxed_core::command::{usage_error, Cell, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr};

#[derive(Command)]
#[command(
    name = "cron list",
    plugin = TaskPlugin,
    about = "List the Cron schedules that still fire and when each fires next"
)]
struct CronList {
    #[arg(
        long,
        help = "Only list schedules of this Task declaration (name or alias)"
    )]
    task: Option<String>,
}

impl Command for CronList {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let schedules = schedules(&*service(&ctx)?, self.task.as_deref()).await?;
        let mut table = Table::new(["id", "name", "task", "expression", "next_due"])
            .empty("No Cron schedules.");
        for (task, info) in schedules {
            table.push([
                Cell::from(info.id.to_string()),
                Cell::opt(info.name),
                Cell::from(task),
                Cell::from(info.expression),
                Cell::from(info.next_due),
            ]);
        }
        Ok(table.into())
    }
}

#[derive(Command)]
#[command(
    name = "cron run",
    plugin = TaskPlugin,
    about = "Submit one run of a schedule now without moving its next fire time",
    long_about = "The argument is a schedule name, <task>/<name> or a schedule id; write <task>/<name> when schedules of different Tasks share a name."
)]
struct CronRun {
    #[arg(help = "Schedule name, <task>/<name> or schedule id")]
    name: String,
}

impl Command for CronRun {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let service = service(&ctx)?;
        if service.process_local() {
            return Err(CronTriggerError::ProcessLocal.into());
        }
        let schedules = schedules(&service, None).await?;
        let id = resolve(&schedules, &self.name)?;
        let task = service.trigger_cron(id).await?;
        Ok(Record::new()
            .field("schedule", id.to_string())
            .field("task_id", task.to_string())
            .into())
    }
}

/// 本 binary 每个声明的计划逐页读到底；`only` 解析成它所属的声明。
async fn schedules(
    service: &TaskService,
    only: Option<&str>,
) -> Result<Vec<(&'static str, CronScheduleInfo)>, AppErr> {
    let tasks = crate::validate_registry().ok();
    let all = || {
        tasks
            .iter()
            .flat_map(|tasks| tasks.iter())
            .map(|declaration| declaration.identity)
    };
    let declared: Vec<&'static str> = match only {
        Some(name) => {
            let declaration = tasks
                .as_ref()
                .and_then(|tasks| tasks.get_by_name(name))
                .ok_or_else(|| unknown_task(name, all()))?;
            vec![declaration.identity]
        }
        None => all().collect(),
    };
    let mut schedules = Vec::new();
    for task in declared {
        let mut after = None;
        loop {
            let page = service
                .cron_schedules_named(task, after, MAX_CRON_SCHEDULE_PAGE)
                .await?;
            let full = page.len() == MAX_CRON_SCHEDULE_PAGE;
            after = page.last().map(|info| info.id);
            schedules.extend(page.into_iter().map(|info| (task, info)));
            if !full {
                break;
            }
        }
    }
    Ok(schedules)
}

/// 计划 id、计划名与 `<task>/<name>` 都能指定计划；同名计划分属多个 Task 时要求写全。
pub(super) fn resolve(
    schedules: &[(&'static str, CronScheduleInfo)],
    wanted: &str,
) -> Result<CronScheduleId, AppErr> {
    let matched: Vec<&(&'static str, CronScheduleInfo)> = schedules
        .iter()
        .filter(|(task, info)| {
            info.id.to_string() == wanted
                || info
                    .name
                    .as_deref()
                    .is_some_and(|name| name == wanted || format!("{task}/{name}") == wanted)
        })
        .collect();
    match matched.as_slice() {
        [(_, info)] => Ok(info.id),
        [] => Err(AppErr::not_found(format!(
            "no Cron schedule is named {wanted}; run `cron list` to see the schedules"
        ))
        .with_code("task_not_found")),
        several => {
            let choices: Vec<String> = several
                .iter()
                .map(|(task, info)| format!("{task}/{}", info.name.as_deref().unwrap_or("-")))
                .collect();
            Err(usage_error(format!(
                "Cron schedule name {wanted} is ambiguous; use one of: {}",
                choices.join(", ")
            )))
        }
    }
}
