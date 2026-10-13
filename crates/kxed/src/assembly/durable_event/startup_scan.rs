//! 启动后扫一遍 `kxed.event.durable` 的死信，本 binary 找不回订阅者的记录按（订阅者, Event）分组告警，
//! 改名漏写 `name` 或 `aliases` 在发布时就能看到，不必等投递路径每 10 秒一条的 warn。

use super::task::{DurableDeliveryError, DurableEventDelivery, DURABLE_EVENT_NAME};
use crate::plugin::{PluginResult, PluginStopToken};
use kxed_event::durable_handler;
use kxed_task::{
    DeadLetterQuery, TaskControlError, TaskId, TaskOutcome, TaskService, MAX_DEAD_LETTER_PAGE,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

pub(crate) const MISSING_METRIC: &str = "kxed_event_durable_handler_missing";
/// 一次启动至多读 16 页死信；更多时告警注明只扫了前一部分，其余仍由投递路径的 warn 暴露。
const MAX_PAGES: usize = 16;
const MAX_LOGGED_GROUPS: usize = 32;
const READ_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Unresolved {
    pub(crate) groups: BTreeMap<(String, String), u64>,
    pub(crate) truncated: bool,
}

pub(crate) async fn scan(service: &TaskService) -> Result<Unresolved, TaskControlError> {
    let mut unresolved = Unresolved::default();
    let mut query = DeadLetterQuery {
        name: Some(DURABLE_EVENT_NAME.to_owned()),
        after: None,
        limit: MAX_DEAD_LETTER_PAGE,
    };
    for _ in 0..MAX_PAGES {
        let page = service.dead_letters(query.clone()).await?;
        for letter in page.letters {
            if let Some(group) = stranded(service, letter.id).await {
                *unresolved.groups.entry(group).or_default() += 1;
            }
        }
        let Some(next) = page.next else {
            return Ok(unresolved);
        };
        query.after = Some(next);
    }
    unresolved.truncated = true;
    Ok(unresolved)
}

/// 死信的最后一次失败是找不到订阅者或 Event 失配，而本 binary 此刻仍找不回时给出分组键。
async fn stranded(service: &TaskService, id: TaskId) -> Option<(String, String)> {
    let read = async {
        let handle = service.lookup::<DurableEventDelivery>(id).await.ok()?;
        handle.outcome().await.ok()
    };
    let outcome = tokio::time::timeout(READ_LIMIT, read).await.ok()??;
    let TaskOutcome::Failed(failure) = &*outcome else {
        return None;
    };
    unresolvable(failure.business_error()?)
}

/// 补了 `aliases` 或改回原 Event 之后已能 `requeue_dead` 的记录不算。
pub(crate) fn unresolvable(error: &DurableDeliveryError) -> Option<(String, String)> {
    let (handler, event) = match error {
        DurableDeliveryError::HandlerMissing { handler, event } => (handler, event),
        DurableDeliveryError::EventMismatch {
            handler, delivered, ..
        } => (handler, delivered),
        _ => return None,
    };
    match durable_handler(handler) {
        Some(declared) if declared.event == event.as_str() => None,
        _ => Some((handler.clone(), event.clone())),
    }
}

pub(crate) fn report(unresolved: &Unresolved) {
    let total: u64 = unresolved.groups.values().sum();
    metrics::gauge!(MISSING_METRIC).set(total as f64);
    for ((handler, event), count) in unresolved.groups.iter().take(MAX_LOGGED_GROUPS) {
        tracing::warn!(
            handler = %handler,
            event = %event,
            count,
            truncated = unresolved.truncated,
            "durable dead letters name a subscriber this binary does not declare; if it was renamed or moved, add aliases = [\"{handler}\"] to its #[on(.., durable, name = \"..\")] and requeue them with TaskService::requeue_dead_letters"
        );
    }
    if unresolved.groups.len() > MAX_LOGGED_GROUPS {
        tracing::warn!(
            groups = unresolved.groups.len(),
            logged = MAX_LOGGED_GROUPS,
            "more durable subscribers are missing than are logged; list them with `task dead list --name kxed.event.durable`"
        );
    }
}

/// RuntimeView 在 TaskPlugin 之后启动时派生；扫完后等停机信号，提前返回会被当成 plugin 任务失败。
pub(crate) async fn run(service: Arc<TaskService>, stop: PluginStopToken) -> PluginResult {
    tokio::select! {
        biased;
        () = stop.cancelled() => return Ok(()),
        scanned = scan(&service) => match scanned {
            Ok(unresolved) => report(&unresolved),
            Err(error) => tracing::warn!(
                %error,
                "the durable dead letter scan at startup did not finish; deliveries still warn when they meet a missing subscriber"
            ),
        },
    }
    stop.cancelled().await;
    Ok(())
}
