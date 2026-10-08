//! Task 的优先级、队列隔离与死信：扣款进高优先级的默认队列并声明死信，报表导出进并发受限的 `reports`
//! 队列，两份报表按命名 Cron 定时导出；运维经 `/admin/tasks/dead` 或 `replay-dead-letters` 命令处理死信。

mod admin;
mod command;
mod jobs;
#[cfg(test)]
mod tests;

use kxed::prelude::*;
use kxed::CronSchedule;

/// 运维路由校验的 bearer token 取自这个环境变量，未设置或不足 `admin::MIN_TOKEN_BYTES` 字节时拒绝启动。
const ADMIN_TOKEN_ENV: &str = "TASK_QUEUES_ADMIN_TOKEN";

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("replay-dead-letters") {
        let replayed = command::replay_dead_letters(ConfigLoader::new()).await?;
        println!("replayed {} dead letters", replayed.len());
        return Ok(());
    }
    let token = App::exit_on_config_error(
        std::env::var(ADMIN_TOKEN_ENV)
            .map_err(|_| format!("{ADMIN_TOKEN_ENV} must be set to protect /admin/tasks")),
    )?;
    App::exit_on_config_error(app(ConfigLoader::new(), token))?
        .run()
        .await
}

/// 队列写在代码默认值里，`tasks` 段的 `[queues.reports]` 或 `KXED__TASKS__QUEUES__REPORTS__CONCURRENCY` 可以覆盖。
/// 服务进程与管理命令都经它加载配置，两边看到同一组队列。
pub(crate) fn with_queue_defaults(loader: ConfigLoader) -> kxed::Result<ConfigLoader> {
    Ok(loader.with_default("tasks.queues.reports.concurrency", 2)?)
}

/// 同一个 Task 类型的两份计划用名字区分；删掉其中一行后，下次启动取消对应的计划。
pub(crate) fn app(loader: ConfigLoader, admin_token: String) -> kxed::Result<App> {
    let admin_token = admin::AdminToken::new(admin_token)?;
    let runtime = RuntimeConfig::from_repository(with_queue_defaults(loader)?.load()?)?;
    Ok(App::new()
        .runtime_config(runtime)
        .provide(jobs::Gateway::default())
        .provide(admin_token)
        .cron_named(
            jobs::DAILY_SALES,
            jobs::ExportReport::named(jobs::DAILY_SALES),
            CronSchedule::parse("0 0 2 * * *")?,
            TaskOptions::default(),
        )
        .cron_named(
            jobs::MONTHLY_LEDGER,
            jobs::ExportReport::named(jobs::MONTHLY_LEDGER),
            CronSchedule::parse("0 0 4 1 * *")?,
            TaskOptions::default(),
        )
        .routes(|router| {
            router
                .route("/charges/{order}", post(jobs::charge))
                .route("/charges/{id}/status", get(jobs::charge_status))
                .route("/reports/{name}", post(jobs::export_report))
                .route("/gateway/{state}", post(jobs::set_gateway));
            admin::routes(router);
        }))
}
