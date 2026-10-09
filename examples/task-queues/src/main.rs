//! Task 的优先级、队列隔离与死信：扣款进高优先级的默认队列并声明死信，报表导出进并发受限的 `reports`
//! 队列，两份报表按命名 Cron 定时导出；运维经 `/admin/tasks/dead` 或 `replay-dead-letters` 命令处理死信。

mod admin;
mod command;
mod config;
mod jobs;
#[cfg(test)]
mod tests;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("replay-dead-letters") {
        let replayed = command::run(ConfigLoader::new()).await?;
        println!("replayed {} dead letters", replayed.len());
        return Ok(());
    }
    app().run().await
}

/// 运维 token 取自 `task_queues.admin_token`，未设置或不足 `admin::MIN_TOKEN_BYTES` 字节时拒绝启动。
/// 同一个 Task 类型的两份计划用名字区分；删掉其中一行后，下次启动取消对应的计划。
pub(crate) fn app() -> App {
    App::new()
        .provide(jobs::Gateway::default())
        .provide_with(|config| Ok(admin::AdminToken::new(config.section()?)?))
        .cron_named(
            jobs::DAILY_SALES,
            "0 0 2 * * *",
            jobs::ExportReport::named(jobs::DAILY_SALES),
        )
        .cron_named(
            jobs::MONTHLY_LEDGER,
            "0 0 4 1 * *",
            jobs::ExportReport::named(jobs::MONTHLY_LEDGER),
        )
        .routes(|router| {
            router
                .route("/charges/{order}", post(jobs::charge))
                .route("/charges/{id}/status", get(jobs::charge_status))
                .route("/reports/{name}", post(jobs::export_report))
                .route("/gateway/{state}", post(jobs::set_gateway));
            admin::routes(router);
        })
}
