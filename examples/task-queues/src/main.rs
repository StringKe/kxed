//! Task 的优先级、队列隔离与死信：扣款进高优先级的默认队列并声明死信，报表导出进并发受限的 `reports`
//! 队列，两份报表按命名 Cron 定时导出；死信用同一 binary 的内建命令 `task dead list/retry/purge` 处理。
//! 下单在业务事务里 `.within(&txn)` 提交扣款与发布事件，Task 存储沿用业务库。

mod backlog;
mod jobs;
mod orders;
#[cfg(test)]
mod tests;

use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;

const DEFAULT_DATABASE: &str = "sqlite://task-queues.sqlite?mode=rwc";

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let loader = ConfigLoader::new().with_default("database.url", DEFAULT_DATABASE)?;
    app().config(loader).run().await
}

/// 同一个 Task 类型的两份计划用名字区分；删掉其中一行后，下次启动取消对应的计划。
pub(crate) fn app() -> App {
    App::new()
        .plugin(SeaOrmPlugin::new().migrate::<orders::Migrator>(orders::lock()))
        .provide(jobs::Gateway::default())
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
        .cron_named(
            backlog::PLAN,
            "0 * * * * *",
            backlog::WatchReportBacklog {
                limit: backlog::REPORT_BACKLOG_LIMIT,
            },
        )
        .routes(|router| {
            router
                .route("/orders/{order}", post(orders::place_order))
                .route("/charges/{order}", post(jobs::charge))
                .route("/charges/{id}/status", get(jobs::charge_status))
                .route("/reports/{name}", post(jobs::export_report))
                .route("/gateway/{state}", post(jobs::set_gateway));
        })
}
