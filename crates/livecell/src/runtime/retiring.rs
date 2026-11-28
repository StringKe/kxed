//! 过期摘除与组件释放分成两步：摘除在持页锁时同步完成，不会被调用方取消打断；
//! `drop_component` 进队列，由周期 sweep 与 shutdown 执行。

use super::{unwind, LivecellRuntime, RuntimeInner};
use crate::{ComponentBox, ComponentEvent, EventCtx, Html, LiveComponent, LiveResult, RenderCtx};
use futures_util::stream::{FuturesUnordered, StreamExt};
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(super) struct Retiring {
    pub(super) page: String,
    pub(super) component: ComponentBox,
}

/// 摘除时换进 PageState 的占位组件：page 已标记 retired，任何调用都到不了它。
pub(super) struct Tombstone;

impl Tombstone {
    pub(super) fn boxed() -> ComponentBox {
        ComponentBox::new(Self)
    }
}

impl LiveComponent for Tombstone {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        Html::text("")
    }
}

impl RuntimeInner {
    /// 队列满时放弃组件而不是无界排队：卡住的 drop 不会让队列只增不减。
    pub(super) fn queue_retiring(&self, page: String, component: ComponentBox) {
        let mut queue = self.retiring.lock().expect("Livecell retiring components");
        if queue.len() < self.config.max_retiring_components {
            queue.push(Retiring { page, component });
            return;
        }
        drop(queue);
        self.counters
            .retiring_overflow
            .fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = self.counters.retiring_warnings.admit() {
            tracing::warn!(target: "kxed::livecell", page = %page, limit = self.config.max_retiring_components, suppressed, "livecell retiring queue is full; component abandoned without drop_component");
        }
    }

    /// mount 已被拒绝，调用方要返回的是拒绝原因；释放失败只能记录，否则组件资源泄漏无人可见。
    pub(super) async fn discard_rejected(&self, page: &str, component: ComponentBox, path: &str) {
        let pending = Requeue::new(self, page.to_string(), component);
        if let Err(error) = pending.release().await {
            if let Some(suppressed) = self.counters.retiring_warnings.admit() {
                tracing::warn!(
                    target: "kxed::livecell",
                    path,
                    error = %error,
                    suppressed,
                    "Livecell component drop failed after rejected mount"
                );
            }
        }
    }

    /// `drop_component` 的期限：超时的组件被放弃，按释放失败返回。
    pub(super) async fn release(&self, component: &mut ComponentBox) -> crate::LiveResult {
        let limit = self.config.drop_timeout;
        match tokio::time::timeout(limit, unwind::drop_component(component)).await {
            Ok(result) => result,
            Err(_) => {
                self.counters.drop_timeouts.fetch_add(1, Ordering::Relaxed);
                Err(crate::LiveError::internal(format!(
                    "drop_component exceeded {limit:?}"
                )))
            }
        }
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

/// 持有尚未释放的组件：调用方在组件调用途中被取消时，组件放回队列，下一次 sweep 或 shutdown 从头再调一次 `drop_component`，不会不经释放就被丢弃。
pub(super) struct Requeue<'a> {
    inner: &'a RuntimeInner,
    job: Option<Retiring>,
}

impl<'a> Requeue<'a> {
    pub(super) fn new(inner: &'a RuntimeInner, page: String, component: ComponentBox) -> Self {
        Self {
            inner,
            job: Some(Retiring { page, component }),
        }
    }

    pub(super) fn component(&mut self) -> &mut ComponentBox {
        &mut self.job.as_mut().expect("guarded component").component
    }

    pub(super) fn into_component(mut self) -> ComponentBox {
        self.job.take().expect("guarded component").component
    }

    pub(super) async fn release(mut self) -> crate::LiveResult {
        let inner = self.inner;
        let result = inner.release(self.component()).await;
        self.job = None;
        result
    }
}

impl Drop for Requeue<'_> {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            self.inner.queue_retiring(job.page, job.component);
        }
    }
}

/// Requeue 在构造 future 时同步建好：未被 poll 就丢弃的 future 同样把组件放回队列。
pub(super) fn drop_one(
    inner: &RuntimeInner,
    job: Retiring,
) -> impl std::future::Future<Output = ()> + '_ {
    let page = job.page.clone();
    let guard = Requeue::new(inner, job.page, job.component);
    async move {
        if let Err(error) = guard.release().await {
            if let Some(suppressed) = inner.counters.retiring_warnings.admit() {
                tracing::warn!(
                    target: "kxed::livecell",
                    page = %page,
                    error = %error,
                    suppressed,
                    "Livecell component drop failed after expiry"
                );
            }
        }
    }
}

/// shutdown 窗口内的释放：窗口结束仍未完成的组件由调用方计数后放弃，不放回队列。
pub(super) async fn retire_component(
    inner: Arc<RuntimeInner>,
    job: Retiring,
) -> (String, crate::LiveResult) {
    let Retiring {
        page,
        mut component,
    } = job;
    let result = inner.release(&mut component).await;
    (page, result)
}
