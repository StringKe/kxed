use super::signals::{Reader, Signals};
use crate::storage::{TaskStore, MAX_STORE_CLAIM_BATCH};
use crate::TaskId;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// 跨进程完成在没有存储通知时只能靠轮询发现。同一实例的全部结果等待者共用一个轮询：每个间隔按批读一次
/// 仍有人等待的任务，只唤醒已经结束的那些，等待者被唤醒后才各自读取结果；没有等待者时轮询退出。
pub(crate) struct ResultPoll(Arc<Inner>);

struct Inner {
    signals: Arc<Signals>,
    store: Arc<dyn TaskStore>,
    interval: Duration,
    timeout: Duration,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    waiting: HashMap<TaskId, usize>,
    polling: bool,
}

pub(crate) struct ResultWait {
    reader: Reader,
    id: TaskId,
    poll: Arc<Inner>,
}

impl ResultPoll {
    pub fn new(
        signals: Arc<Signals>,
        store: Arc<dyn TaskStore>,
        interval: Duration,
        timeout: Duration,
    ) -> Self {
        Self(Arc::new(Inner {
            signals,
            store,
            interval,
            timeout,
            state: Mutex::default(),
        }))
    }

    /// 本机完成与其他实例转发的完成提示经同一个读者立即唤醒，轮询只补足收不到提示的完成。
    pub fn subscribe(&self, id: TaskId) -> ResultWait {
        let reader = self.0.signals.subscribe(id);
        let mut state = self.0.lock();
        *state.waiting.entry(id).or_default() += 1;
        if !state.polling {
            state.polling = true;
            tokio::spawn(poll(self.0.clone()));
        }
        drop(state);
        ResultWait {
            reader,
            id,
            poll: self.0.clone(),
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}

impl ResultWait {
    pub async fn changed(&mut self) {
        self.reader.changed().await;
    }
}

impl Drop for ResultWait {
    fn drop(&mut self) {
        let mut state = self.poll.lock();
        if let Some(count) = state.waiting.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                state.waiting.remove(&self.id);
            }
        }
    }
}

async fn poll(inner: Arc<Inner>) {
    loop {
        tokio::time::sleep(inner.interval).await;
        let waiting = {
            let mut state = inner.lock();
            if state.waiting.is_empty() {
                state.polling = false;
                return;
            }
            state.waiting.keys().copied().collect::<Vec<_>>()
        };
        for chunk in waiting.chunks(MAX_STORE_CLAIM_BATCH) {
            let read =
                tokio::time::timeout(inner.timeout, inner.store.settled_among(chunk.to_vec()))
                    .await;
            // 读取失败时唤醒这一批，由等待者各自读取并照常返回存储错误。
            let settled = match read {
                Ok(Ok(settled)) => settled,
                _ => chunk.to_vec(),
            };
            for id in settled {
                inner.signals.wake(id);
            }
        }
    }
}
