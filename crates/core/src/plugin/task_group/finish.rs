use super::{OwnedTaskKind, TaskGroup};
use crate::plugin::tasks::{bounded_failure, PLUGIN_FAILURE_CAPACITY};
use crate::plugin::PluginError;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl TaskGroup {
    pub(crate) async fn finish(&self, timeout: Duration) -> Vec<PluginError> {
        self.request_stop();
        let tasks = std::mem::take(&mut self.state.lock().tasks);
        let mut async_aborts = Vec::new();
        let mut blocking_cancellations = Vec::new();
        let mut async_pending = FuturesUnordered::new();
        let mut blocking_pending = FuturesUnordered::new();
        for task in tasks.into_values() {
            match task.into_kind() {
                OwnedTaskKind::Async(task) => {
                    async_aborts.push(task.abort_handle());
                    async_pending.push(task);
                }
                OwnedTaskKind::Blocking(task) => {
                    blocking_cancellations.push(task.cancel_handle());
                    blocking_pending.push(task.join());
                }
            }
        }
        let mut owner_failures = Vec::new();
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        let timed_out = loop {
            if async_pending.is_empty() && blocking_pending.is_empty() {
                break false;
            }
            tokio::select! {
                biased;
                result = async_pending.next(), if !async_pending.is_empty() => {
                    if let Some(Err(error)) = result {
                        record_failure(&mut owner_failures, error.to_string());
                    }
                }
                result = blocking_pending.next(), if !blocking_pending.is_empty() => {
                    if let Some(Err(error)) = result {
                        record_failure(&mut owner_failures, error);
                    }
                }
                _ = &mut deadline => break true,
            }
        };
        if timed_out {
            for cancelled in blocking_cancellations {
                cancelled.store(true, Ordering::Release);
            }
            drop(blocking_pending);
            for abort in async_aborts {
                abort.abort();
            }
            while let Some(result) = async_pending.next().await {
                if let Err(error) = result {
                    if !error.is_cancelled() {
                        record_failure(&mut owner_failures, error.to_string());
                    }
                }
            }
        }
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

fn record_failure(failures: &mut Vec<String>, message: String) {
    if failures.len() < PLUGIN_FAILURE_CAPACITY {
        failures.push(bounded_failure(message));
    }
}
