//! Task 的优先级、队列隔离与死信：扣款进高优先级的默认队列并声明死信，报表导出进并发受限的 `reports`
//! 队列；运维经 `/admin/tasks/dead` 查看、重放与清理死信。

mod admin;
mod jobs;
#[cfg(test)]
mod tests;

use kxed::prelude::*;

/// 运维路由校验的 bearer token 取自这个环境变量，未设置或不足 `admin::MIN_TOKEN_BYTES` 字节时拒绝启动。
const ADMIN_TOKEN_ENV: &str = "TASK_QUEUES_ADMIN_TOKEN";

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let token = App::exit_on_config_error(
        std::env::var(ADMIN_TOKEN_ENV)
            .map_err(|_| format!("{ADMIN_TOKEN_ENV} must be set to protect /admin/tasks")),
    )?;
    App::exit_on_config_error(app(ConfigLoader::new(), token))?
        .run()
        .await
}

/// 队列写在代码默认值里，`tasks` 段的 `[queues.reports]` 或 `KXED__TASKS__QUEUES__REPORTS__CONCURRENCY` 可以覆盖。
pub(crate) fn app(loader: ConfigLoader, admin_token: String) -> kxed::Result<App> {
    let admin_token = admin::AdminToken::new(admin_token)?;
    let repository = loader
        .with_default("tasks.queues.reports.concurrency", 2)?
        .load()?;
    let runtime = RuntimeConfig::from_repository(repository)?;
    Ok(App::new()
        .runtime_config(runtime)
        .provide(jobs::Gateway::default())
        .provide(admin_token)
        .routes(|router| {
            router
                .route("/charges/{order}", post(jobs::charge))
                .route("/charges/{id}/status", get(jobs::charge_status))
                .route("/reports/{name}", post(jobs::export_report))
                .route("/gateway/{state}", post(jobs::set_gateway));
            admin::routes(router);
        }))
}
