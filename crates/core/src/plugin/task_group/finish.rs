use super::{OwnedTask, OwnedTaskKind, PluginTasks, TaskGroup};
use crate::plugin::context::budget_slice;
use crate::plugin::tasks::{bounded_failure, PLUGIN_FAILURE_CAPACITY};
use crate::plugin::PluginError;
use futures_util::stream::FuturesUnordered;
use futures_util::{FutureExt, StreamExt};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

struct FinishingTasks<'a> {
    group: &'a TaskGroup,
    tasks: HashMap<u64, OwnedTask>,
    finished: bool,
}

impl Drop for FinishingTasks<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        // cleanup 被取消时仍须保留 JoinHandle，后续 shutdown 才能等到 abort 真正完成。
        let mut state = self.group.state.lock();
        for (id, task) in self.tasks.drain() {
            task.abort();
            if !task.is_finished() {
                state.tasks.insert(id, task);
            }
        }
    }
}

impl PluginTasks {
    /// drain hook 返回后 manager 等本组 managed task 时，从剩余预算里留出 `slice(fraction, floor)`
    /// （不超过剩余的一半）给本 plugin 的 shutdown 与其后的 plugin；留出之前仍未结束的 task 照常中止。
    pub fn reserve_after_drain(&self, fraction: f32, floor: Duration) {
        self.group.state.lock().drain_reserve = Some((fraction, floor));
    }
}

impl TaskGroup {
    pub(crate) fn drain_budget(&self, total: Duration, remaining: Duration) -> Duration {
        let reserve = self
            .state
            .lock()
            .drain_reserve
            .map_or(Duration::ZERO, |(fraction, floor)| {
                budget_slice(total, remaining, fraction, floor)
            });
        remaining.saturating_sub(reserve.min(remaining / 2))
    }

    pub(crate) async fn finish(&self, timeout: Duration) -> Vec<PluginError> {
        self.request_stop();
        let mut owner = FinishingTasks {
            group: self,
            tasks: std::mem::take(&mut self.state.lock().tasks),
            finished: false,
        };
        let mut async_aborts = Vec::new();
        let mut blocking_cancellations = Vec::new();
        let mut async_pending = FuturesUnordered::new();
        let mut blocking_pending = FuturesUnordered::new();
        let mut detachable_cancellations = Vec::new();
        let mut detachable_pending = FuturesUnordered::new();
        let mut running = HashMap::new();
        for (&id, task) in owner.tasks.iter_mut() {
            running.insert(id, task.name.clone());
            match task.task.as_mut().expect("managed task is present") {
                OwnedTaskKind::Async(task) => {
                    async_aborts.push(task.abort_handle());
                    async_pending.push(task.map(move |result| (id, result)));
                }
                OwnedTaskKind::Blocking(task) => {
                    blocking_cancellations.push(task.cancel_handle());
                    blocking_pending.push(task.join().map(move |result| (id, result)));
                }
                OwnedTaskKind::Detachable(task) => {
                    detachable_cancellations.push(task.observer());
                    detachable_pending.push(task.joined().map(move |()| id));
                }
            }
        }
        let mut owner_failures = Vec::new();
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        let timed_out = loop {
            if async_pending.is_empty()
                && blocking_pending.is_empty()
                && detachable_pending.is_empty()
            {
                break false;
            }
            tokio::select! {
                biased;
                Some((id, result)) = async_pending.next(), if !async_pending.is_empty() => {
                    running.remove(&id);
                    if let Err(error) = result {
                        record_join_error(&mut owner_failures, error);
                    }
                }
                Some((id, result)) = blocking_pending.next(), if !blocking_pending.is_empty() => {
                    running.remove(&id);
                    if let Err(error) = result {
                        record_failure(&mut owner_failures, error);
                    }
                }
                Some(id) = detachable_pending.next(), if !detachable_pending.is_empty() => {
                    running.remove(&id);
                }
                _ = &mut deadline => break true,
            }
        };
        if timed_out {
            let mut unfinished = running.into_values().collect::<Vec<_>>();
            unfinished.sort();
            tracing::warn!(
                target: "kxed::plugin",
                plugin = self.plugin,
                tasks = ?unfinished,
                timeout_ms = timeout.as_millis() as u64,
                status = "timeout",
                "plugin managed tasks did not stop before the deadline and are aborted"
            );
            for cancelled in blocking_cancellations {
                cancelled.store(true, Ordering::Release);
            }
            drop(blocking_pending);
            drop(detachable_pending);
            let mut handed_over = detachable_cancellations
                .into_iter()
                .filter(|task| task.cancel())
                .map(|task| task.joined())
                .collect::<FuturesUnordered<_>>();
            for abort in async_aborts {
                abort.abort();
            }
            while let Some((_, result)) = async_pending.next().await {
                if let Err(error) = result {
                    record_join_error(&mut owner_failures, error);
                }
            }
            while handed_over.next().await.is_some() {}
        }
        owner.finished = true;
        finish_errors(self, owner_failures, timed_out, timeout)
    }
}

fn finish_errors(
    group: &TaskGroup,
    owner_failures: Vec<String>,
    timed_out: bool,
    timeout: Duration,
) -> Vec<PluginError> {
    let mut errors = std::mem::take(&mut group.state.lock().completed);
    let retained = PLUGIN_FAILURE_CAPACITY.saturating_sub(timed_out as usize);
    errors.truncate(retained);
    let remaining = retained.saturating_sub(errors.len());
    errors.extend(owner_failures.into_iter().take(remaining).map(|message| {
        PluginError::TaskFailed {
            plugin: group.plugin,
            task: "managed-task-owner".to_string(),
            message,
        }
    }));
    if timed_out {
        errors.push(PluginError::TaskTimeout {
            plugin: group.plugin,
            timeout,
        });
    }
    errors
}

/// task 只会被本组 abort：超时分支，或上一次被取消的 finish 在 drop 时。取消是收尾的正常结局，不是 task 失败。
fn record_join_error(failures: &mut Vec<String>, error: tokio::task::JoinError) {
    if !error.is_cancelled() {
        record_failure(failures, error.to_string());
    }
}

fn record_failure(failures: &mut Vec<String>, message: String) {
    if failures.len() < PLUGIN_FAILURE_CAPACITY {
        failures.push(bounded_failure(message));
    }
}
