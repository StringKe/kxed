//! 过期摘除与组件释放分成两步：摘除在持页锁时同步完成，不会被调用方取消打断；
//! `drop_component` 进队列，由周期 sweep 与 shutdown 执行。

use super::{unwind, LivecellRuntime, RuntimeInner};
use crate::{ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, RenderContext};
use futures_util::stream::{FuturesUnordered, StreamExt};

pub(super) struct Retiring {
    pub(super) page: String,
    pub(super) component: Box<dyn LiveComponent>,
}

/// 摘除时换进 PageState 的占位组件：page 已标记 retired，任何调用都到不了它。
pub(super) struct Tombstone;

impl LiveComponent for Tombstone {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("")
    }
}

impl RuntimeInner {
    pub(super) fn queue_retiring(&self, page: String, component: Box<dyn LiveComponent>) {
        self.retiring
            .lock()
            .expect("Livecell retiring components")
            .push(Retiring { page, component });
    }

    pub(super) fn take_retiring(&self) -> Vec<Retiring> {
        std::mem::take(&mut *self.retiring.lock().expect("Livecell retiring components"))
    }

    pub(super) fn retiring_len(&self) -> usize {
        self.retiring
            .lock()
            .expect("Livecell retiring components")
            .len()
    }
}

impl LivecellRuntime {
    /// 各组件并发释放，一个卡住的 drop 不拖住其余组件。
    pub(super) async fn drop_retiring(&self) {
        let mut running: FuturesUnordered<_> = self
            .inner
            .take_retiring()
            .into_iter()
            .map(|job| drop_one(&self.inner, job))
            .collect();
        while running.next().await.is_some() {}
    }
}

/// 执行中被取消的释放放回队列，下一次 sweep 或 shutdown 从头再调一次 `drop_component`。
struct Requeue<'a> {
    inner: &'a RuntimeInner,
    job: Option<Retiring>,
}

impl Drop for Requeue<'_> {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            self.inner.queue_retiring(job.page, job.component);
        }
    }
}

async fn drop_one(inner: &RuntimeInner, job: Retiring) {
    let mut guard = Requeue {
        inner,
        job: Some(job),
    };
    let result = match guard.job.as_mut() {
        Some(job) => unwind::drop_component(job.component.as_mut()).await,
        None => Ok(()),
    };
    let Some(job) = guard.job.take() else {
        return;
    };
    if let Err(error) = result {
        tracing::warn!(page = %job.page, error = %error, "Livecell component drop failed after expiry");
    }
}

/// shutdown 窗口内的释放：窗口结束仍未完成的组件由调用方计数后放弃，不再回队列。
pub(super) async fn retire_component(job: Retiring) -> (String, Result<(), String>) {
    let Retiring {
        page,
        mut component,
    } = job;
    let result = unwind::drop_component(component.as_mut()).await;
    (page, result)
}
