//! 启动后扫一遍 `kxed.event.durable` 的死信与在途记录，本 binary 找不回订阅者的记录按（订阅者, Event）分组告警，改名漏写 `name` 或 `aliases` 在发布时就能看到，不必等投递路径每 10 秒一条的 warn。

use super::task::{DurableDeliveryError, DurableEventDelivery, AFTER_COMMIT, DURABLE_EVENT_NAME};
use crate::plugin::{PluginResult, PluginStopToken};
use futures_util::stream::{self, StreamExt};
use kxed_core::CallFailure;
use kxed_runtime::event::durable_handler;
use kxed_runtime::task::{
    DeadLetter, DeadLetterQuery, TaskControlError, TaskId, TaskOutcome, TaskService,
    MAX_DEAD_LETTER_PAGE,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

pub(crate) const MISSING_METRIC: &str = "kxed_event_durable_handler_missing_records";
/// 一次启动至多读 16 页死信；更多时告警注明只扫了前一部分，其余仍由投递路径的 warn 暴露。
const MAX_PAGES: usize = 16;
/// 在途记录至多读 512 条（各带输入）；更多时同样注明只扫了前一部分。
const MAX_IN_FLIGHT: usize = 512;
const MAX_LOGGED_GROUPS: usize = 32;
const READ_LIMIT: Duration = Duration::from_secs(5);
/// 每个进程启动时都扫一遍：逐条回读只给按 code 可能找不回订阅者的死信，并发也有上限。
const READ_CONCURRENCY: usize = 4;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Unresolved {
    pub(crate) groups: BTreeMap<(String, String), u64>,
    pub(crate) truncated: bool,
}

pub(crate) async fn scan(service: &TaskService) -> Result<Unresolved, TaskControlError> {
    let mut unresolved = Unresolved::default();
    dead_letters(service, &mut unresolved).await?;
    // 第三方存储可以不支持按名字列举；死信的结论照常报告，在途部分记为未扫完。
    match service
        .unfinished_inputs::<DurableEventDelivery>(MAX_IN_FLIGHT)
        .await
    {
        Ok((deliveries, full)) => {
            unresolved.truncated |= full;
            for group in deliveries.iter().filter_map(in_flight) {
                *unresolved.groups.entry(group).or_default() += 1;
            }
        }
        Err(error) => {
            unresolved.truncated = true;
            tracing::warn!(%error, "in-flight durable deliveries were not scanned at startup; they still warn when they meet a missing subscriber");
        }
    }
    Ok(unresolved)
}

/// 在途记录还没失败过：指名的订阅者本 binary 找不回，或它改听了另一个 Event，投递时就会按 `HandlerMissing` 或 `EventMismatch` 失败。
pub(crate) fn in_flight(delivery: &DurableEventDelivery) -> Option<(String, String)> {
    if delivery.handler == AFTER_COMMIT {
        return None;
    }
    unresolvable(&DurableDeliveryError::HandlerMissing {
        handler: delivery.handler.clone(),
        event: delivery.event.clone(),
    })
}

async fn dead_letters(
    service: &TaskService,
    unresolved: &mut Unresolved,
) -> Result<(), TaskControlError> {
    let mut query = DeadLetterQuery {
        name: Some(DURABLE_EVENT_NAME.to_owned()),
        after: None,
        limit: MAX_DEAD_LETTER_PAGE,
    };
    for _ in 0..MAX_PAGES {
        let page = service.dead_letters(query.clone()).await?;
        let candidates: Vec<TaskId> = page
            .letters
            .iter()
            .filter(|letter| candidate(letter))
            .map(|letter| letter.id)
            .collect();
        let mut reads = stream::iter(candidates)
            .map(|id| stranded(service, id))
            .buffer_unordered(READ_CONCURRENCY);
        while let Some(read) = reads.next().await {
            if let Some(group) = read {
                *unresolved.groups.entry(group).or_default() += 1;
            }
        }
        let Some(next) = page.next else {
            return Ok(());
        };
        query.after = Some(next);
    }
    unresolved.truncated = true;
    Ok(())
}

/// 列表里的 code 已经排除了业务失败的死信；读不出 code（结果已回收或读页超时）的仍逐条回读。
pub(crate) fn candidate(letter: &DeadLetter) -> bool {
    let Some(failure) = &letter.failure else {
        return true;
    };
    let missing = DurableDeliveryError::HandlerMissing {
        handler: String::new(),
        event: String::new(),
    };
    let mismatch = DurableDeliveryError::EventMismatch {
        handler: String::new(),
        delivered: String::new(),
        expected: String::new(),
    };
    [missing.code(), mismatch.code()].contains(&failure.code)
}

/// 死信的最后一次失败是找不到订阅者或 Event 失配，而本 binary 此刻仍找不回时给出分组键。
async fn stranded(service: &TaskService, id: TaskId) -> Option<(String, String)> {
    let read = async {
        let handle = service.lookup_task::<DurableEventDelivery>(id).await.ok()?;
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
            "durable dead letters or in-flight deliveries name a subscriber this binary does not declare; if it was renamed or moved, add aliases = [\"{handler}\"] to its #[on(.., durable, name = \"..\")], then in-flight deliveries run and dead letters can be requeued with TaskService::requeue_dead_letters"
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
