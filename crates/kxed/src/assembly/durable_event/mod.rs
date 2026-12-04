//! `#[on(E, durable)]` 的投递：每个 durable 订阅者一条持久 NormalTask（名字 `kxed.event.durable`），至少一次执行、重试与死信都由 Task 存储承担；带 `.within` 的发布另有一条提交后派发其余订阅者的记录。

mod emit;
mod error;
mod key;
mod publication;
pub(super) mod startup_scan;
#[cfg(test)]
mod startup_scan_tests;
mod task;
#[cfg(test)]
mod tests;

pub use emit::Emit;
pub use error::EmitError;
pub(crate) use task::DURABLE_EVENT_NAME;

/// 默认 assembly 只在应用真的要用 Task 时打开存储：框架自带的投递 Task 不算，durable 订阅者算。
pub(crate) fn needs_task_storage(tasks: &kxed_runtime::task::Tasks) -> bool {
    tasks
        .iter()
        .any(|declaration| declaration.name != DURABLE_EVENT_NAME)
        || kxed_runtime::event::has_durable_subscribers()
}

/// 预检 `#[on(E, durable)]` 持久事件订阅是否具备持久 Task 存储：
/// 内存 Task 存储与内存 SQLite（如 `sqlite::memory:` / `mode=memory`）无法在重启后保留 durable 投递，
/// 因此在 `config check` 与 `App::start` 阶段即前置拦截并列出受影响的订阅者。
pub(crate) fn check_configured(
    task_storage: &crate::runtime::TaskStorageBackend,
    has_custom_task_store: bool,
) -> crate::plugin::PluginResult {
    // `kxed` 自身 lib 单元测试中声明了仅用于单元测试的 `#[on(..., durable)]` 夹具；
    // 生产构建与所有下游 crate/集成测试二进制（`not(test)`）均完整扫描全部 `EventOn`。
    #[cfg(test)]
    let subscribers: Vec<String> = Vec::new();
    #[cfg(not(test))]
    let subscribers: Vec<String> = {
        let mut subscribers: Vec<String> = inventory::iter::<kxed_runtime::event::EventOn>
            .into_iter()
            .filter(|on| on.delivery == kxed_runtime::event::OnDelivery::Durable)
            .map(|on| format!("{} ({})", on.handler, on.event))
            .collect();
        subscribers.sort();
        subscribers.dedup();
        subscribers
    };
    check_configured_for(task_storage, has_custom_task_store, &subscribers)
}

fn check_configured_for(
    task_storage: &crate::runtime::TaskStorageBackend,
    has_custom_task_store: bool,
    subscribers: &[String],
) -> crate::plugin::PluginResult {
    if subscribers.is_empty() || has_custom_task_store || !task_storage.is_ephemeral() {
        return Ok(());
    }
    Err(crate::plugin::PluginError::config(format!(
        "#[on(E, durable)] subscribers ({}) require persistent Task storage, but Task storage is configured in memory (or in-memory SQLite); enable feature task-sqlite, task-postgres, task-mysql or task-redis and set a persistent tasks.storage.url (or database.url, not sqlite::memory:), or inject a store with App::task_store",
        subscribers.join(", ")
    )))
}

#[cfg(test)]
mod preflight_tests {
    use super::check_configured_for;
    use crate::runtime::TaskStorageBackend;

    #[test]
    fn memory_storage_is_rejected_when_durable_subscribers_exist() {
        let subscribers = vec!["billing::charge (OrderPaid)".to_owned()];
        let err = check_configured_for(&TaskStorageBackend::Memory, false, &subscribers)
            .expect_err("must reject memory task storage for durable subscribers");
        let message = err.to_string();
        assert!(message.contains("billing::charge (OrderPaid)"), "{message}");
        assert!(message.contains("tasks.storage.url"), "{message}");
    }

    #[test]
    fn memory_storage_is_allowed_without_durable_subscribers_or_with_custom_store() {
        check_configured_for(&TaskStorageBackend::Memory, false, &[])
            .expect("plain in-memory tasks without durable subscribers must pass");
        let subscribers = vec!["billing::charge (OrderPaid)".to_owned()];
        check_configured_for(&TaskStorageBackend::Memory, true, &subscribers)
            .expect("custom App::task_store satisfies durable subscriber storage");
    }

    #[cfg(feature = "task-sql")]
    #[test]
    fn in_memory_sqlite_is_rejected_when_durable_subscribers_exist() {
        let subscribers = vec!["billing::charge (OrderPaid)".to_owned()];
        for url in [
            "sqlite::memory:",
            "sqlite://:memory:",
            "sqlite:file::memory:",
            "sqlite:file:durable_test?mode=memory&cache=shared",
        ] {
            let config = kxed_runtime::task::storage::SqlTaskStoreConfig::default().with_url(url);
            let sql_backend = TaskStorageBackend::Sql(config.clone());
            let err = check_configured_for(&sql_backend, false, &subscribers)
                .expect_err(&format!("must reject in-memory SQLite `{url}`"));
            let message = err.to_string();
            assert!(message.contains("billing::charge (OrderPaid)"), "{message}");
            assert!(message.contains("sqlite::memory:"), "{message}");

            let business_backend = TaskStorageBackend::Business(config);
            check_configured_for(&business_backend, false, &subscribers).expect_err(&format!(
                "must reject in-memory SQLite business storage `{url}`"
            ));

            check_configured_for(&sql_backend, false, &[])
                .expect("in-memory SQLite without durable subscribers must pass");
            check_configured_for(&sql_backend, true, &subscribers)
                .expect("custom App::task_store overrides in-memory SQLite");
        }
    }

    #[cfg(feature = "task-sql")]
    #[test]
    fn sql_storage_satisfies_durable_subscriber_preflight() {
        let subscribers = vec!["billing::charge (OrderPaid)".to_owned()];
        let backend =
            TaskStorageBackend::Sql(kxed_runtime::task::storage::SqlTaskStoreConfig::default());
        check_configured_for(&backend, false, &subscribers)
            .expect("SQL task storage satisfies durable subscriber preflight");
    }
}
