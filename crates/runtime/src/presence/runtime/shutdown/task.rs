use crate::presence::types::PresenceShutdownError;
use parking_lot::Mutex;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant as TokioInstant;

pub(super) struct AbortOnDropPresenceTask<'a> {
    task: Option<JoinHandle<()>>,
    owner: &'a Mutex<Option<JoinHandle<()>>>,
}

impl<'a> AbortOnDropPresenceTask<'a> {
    pub(super) fn new(task: JoinHandle<()>, owner: &'a Mutex<Option<JoinHandle<()>>>) -> Self {
        Self {
            task: Some(task),
            owner,
        }
    }

    pub(super) async fn finish(
        mut self,
        deadline: TokioInstant,
    ) -> Result<(), PresenceShutdownError> {
        let remaining = deadline.saturating_duration_since(TokioInstant::now());
        let task = self.task.as_mut().expect("presence task");
        match tokio::time::timeout(remaining, &mut *task).await {
            Ok(Ok(())) => {
                self.task.take();
                Ok(())
            }
            Ok(Err(error)) if error.is_cancelled() => {
                self.task.take();
                Ok(())
            }
            Ok(Err(error)) => {
                self.task.take();
                Err(PresenceShutdownError::Task(error.to_string()))
            }
            Err(_) => {
                task.abort();
                let _ = task.await;
                self.task.take();
                Err(PresenceShutdownError::Timeout)
            }
        }
    }
}

impl Drop for AbortOnDropPresenceTask<'_> {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            // abort 仅发出取消信号，句柄放回锁槽留给后续 shutdown 等待实际析构。
            *self.owner.lock() = Some(task);
        }
    }
}

pub(super) fn cleanup_deadline(timeout: Duration) -> TokioInstant {
    TokioInstant::now().checked_add(timeout).unwrap_or_else(|| {
        // 超大窗口复用 Tokio duration timer 的远期 deadline，避免饱和前溢出 panic。
        tokio::time::sleep(timeout).deadline()
    })
}

pub(super) fn combine_presence_shutdown(
    drain: Result<(), PresenceShutdownError>,
    task: Result<(), PresenceShutdownError>,
) -> Result<(), PresenceShutdownError> {
    match (drain, task) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
        (Err(drain), Err(task)) => Err(PresenceShutdownError::Multiple(vec![
            drain.to_string(),
            task.to_string(),
        ])),
    }
}
