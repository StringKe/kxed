use super::super::service_support::settled;
use kxed_runtime::task::{TaskHandle, TaskOutcome, TaskSpec};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// 逐个等待句柄结算，只在整个 `stall` 窗口内 `progress` 与已结算数都不变时判定停滞。
pub async fn settle_while_progressing<T: TaskSpec>(
    handles: &[TaskHandle<T>],
    stall: Duration,
    progress: impl Fn() -> usize,
) -> Vec<Arc<TaskOutcome<T::Output, T::Error>>> {
    let mut outcomes = Vec::with_capacity(handles.len());
    let mut observed = progress();
    let mut deadline = Instant::now() + stall;
    for handle in handles {
        let wait = settled(handle);
        tokio::pin!(wait);
        loop {
            tokio::select! {
                result = &mut wait => match result {
                    Ok(outcome) => break outcomes.push(outcome),
                    Err(error) => panic!("result read failed: {error}, status: {:?}", handle.status().await),
                },
                () = tokio::time::sleep_until(deadline) => {
                    let current = progress() + outcomes.len();
                    if current == observed {
                        let mut statuses = Vec::with_capacity(handles.len());
                        for handle in handles {
                            statuses.push(handle.status().await);
                        }
                        panic!("no progress within {stall:?} at {current}, statuses: {statuses:?}");
                    }
                    observed = current;
                    deadline = Instant::now() + stall;
                }
            }
        }
    }
    outcomes
}
