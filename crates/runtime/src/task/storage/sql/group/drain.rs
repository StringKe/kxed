use super::{GroupCommit, Queued, Write, fair};
use crate::task::storage::sql::SqlTaskStore;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

/// 批次在独立 task 中执行：队列排空时退出，写入入队时按通道数再拉起。
pub(super) async fn drain(mut store: SqlTaskStore, group: Arc<GroupCommit>) {
    let mut running = Running {
        group: group.clone(),
        armed: true,
    };
    let mut run = fair::Run::start();
    loop {
        let pending = {
            let mut state = group.state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.queue.is_empty() {
                state.running -= 1;
                group.metrics.set_busy(state.running);
                running.armed = false;
                return;
            }
            match group.fair.gap(&run) {
                Some(gap) => Err(gap),
                None => {
                    let pending = std::mem::take(&mut state.queue);
                    state.in_flight_take_items += pending.len();
                    Ok(pending)
                }
            }
        };
        let pending = match pending {
            Err(gap) => {
                tokio::time::sleep(gap).await;
                run = fair::Run::start();
                continue;
            }
            Ok(pending) => pending,
        };
        let batch = take(&group, pending, &mut store);
        store.commit_group(&group, batch).await;
    }
}

pub(super) struct SelectedBatch {
    pub(super) batch: Vec<Write>,
    pub(super) rest: Vec<Queued>,
    pub(super) taken_bytes: usize,
    pub(super) taken_admit_items: usize,
    pub(super) taken_admit_bytes: usize,
    pub(super) wait: Duration,
}

pub(super) fn select_batch(
    mut pending: Vec<Queued>,
    limit: usize,
    store: &mut SqlTaskStore,
) -> SelectedBatch {
    // 稳定排序：同优先级仍按入队顺序。
    pending.sort_by_key(|queued| queued.write.priority());
    store.table_state = pending[0].table_state.clone();
    let count = pending
        .iter()
        .take(limit)
        .take_while(|queued| Arc::ptr_eq(&queued.table_state, &store.table_state))
        .count();
    let rest = if count < pending.len() {
        pending.split_off(count)
    } else {
        Vec::new()
    };
    let now = std::time::Instant::now();
    let mut wait = Duration::ZERO;
    let mut taken_bytes = 0;
    let mut taken_admit_items = 0;
    let mut taken_admit_bytes = 0;
    let mut batch = Vec::with_capacity(count);
    for queued in pending {
        wait += now.saturating_duration_since(queued.at);
        let weight = queued.write.weight();
        taken_bytes += weight;
        if queued.write.admits() {
            taken_admit_items += 1;
            taken_admit_bytes += weight;
        }
        batch.push(queued.write);
    }
    SelectedBatch {
        batch,
        rest,
        taken_bytes,
        taken_admit_items,
        taken_admit_bytes,
        wait,
    }
}

fn take(group: &Arc<GroupCommit>, pending: Vec<Queued>, store: &mut SqlTaskStore) -> Vec<Write> {
    let pending_len = pending.len();
    let mut selected = select_batch(pending, group.fair.batch_limit(), store);
    let taken = selected.batch.len();
    group.metrics.dequeued(taken, selected.wait);
    let spawn = {
        let mut state = group.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.in_flight_take_items -= pending_len;
        state.bytes -= selected.taken_bytes;
        state.admit_items -= selected.taken_admit_items;
        state.admit_bytes -= selected.taken_admit_bytes;
        #[cfg(test)]
        {
            state.dequeued += taken;
        }
        if !selected.rest.is_empty() {
            if state.queue.is_empty() {
                state.queue = selected.rest;
            } else {
                selected.rest.append(&mut state.queue);
                state.queue = selected.rest;
            }
        }
        if !state.queue.is_empty() && state.running < group.mode.lanes() {
            let to_spawn = group.mode.lanes() - state.running;
            state.running += to_spawn;
            group.metrics.set_busy(state.running);
            to_spawn
        } else {
            0
        }
    };
    for _ in 0..spawn {
        tokio::spawn(drain(store.clone(), group.clone()));
    }
    selected.batch
}

/// drain 因 panic 或 runtime 关闭被丢弃时归还运行名额，下一次写入会重新拉起 drain。
struct Running {
    group: Arc<GroupCommit>,
    armed: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.armed {
            let mut state = self
                .group
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            state.running -= 1;
            self.group.metrics.set_busy(state.running);
        }
    }
}
