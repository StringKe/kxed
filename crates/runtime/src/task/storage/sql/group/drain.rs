use super::{fair, GroupCommit, State, Write};
use crate::task::storage::sql::SqlTaskStore;
use std::sync::{Arc, PoisonError};

/// 批次在独立 task 中执行：队列排空时退出，写入入队时按通道数再拉起。
pub(super) async fn drain(mut store: SqlTaskStore, group: Arc<GroupCommit>) {
    let mut running = Running {
        group: group.clone(),
        armed: true,
    };
    let mut run = fair::Run::start();
    loop {
        let rest = {
            let mut state = group.state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.queue.is_empty() {
                state.running -= 1;
                group.metrics.set_busy(state.running);
                running.armed = false;
                return;
            }
            group.fair.gap(&run)
        };
        if let Some(gap) = rest {
            tokio::time::sleep(gap).await;
            run = fair::Run::start();
            continue;
        }
        let batch = {
            let mut state = group.state.lock().unwrap_or_else(PoisonError::into_inner);
            // 并发的另一条 drain 可能已取走队列，回到循环头统一退出。
            if state.queue.is_empty() {
                continue;
            }
            take(&group, &mut state, &mut store)
        };
        store.commit_group(&group, batch).await;
    }
}

fn take(group: &GroupCommit, state: &mut State, store: &mut SqlTaskStore) -> Vec<Write> {
    // 稳定排序：同优先级仍按入队顺序。
    state.queue.sort_by_key(|queued| queued.write.priority());
    store.table_state = state.queue[0].table_state.clone();
    let take = state
        .queue
        .iter()
        .take(group.fair.batch_limit())
        .take_while(|queued| Arc::ptr_eq(&queued.table_state, &store.table_state))
        .count();
    let taken = state.queue.drain(..take).collect::<Vec<_>>();
    #[cfg(test)]
    {
        state.dequeued += take;
    }
    let now = std::time::Instant::now();
    let wait = taken.iter().map(|queued| now - queued.at).sum();
    group.metrics.dequeued(take, wait);
    let batch = taken
        .into_iter()
        .map(|queued| queued.write)
        .collect::<Vec<_>>();
    state.bytes -= batch.iter().map(Write::weight).sum::<usize>();
    for write in &batch {
        if write.admits() {
            state.admit_items -= 1;
            state.admit_bytes -= write.weight();
        }
    }
    batch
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
