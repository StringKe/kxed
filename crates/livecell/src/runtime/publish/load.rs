//! `MountCtx::load_async` 与组件流的后台执行：完成的结果与流元素先进本页的收件箱，由一个任务在一次页锁里逐条交给 `info` 或 `on_stream` 并只渲染一次。
//! 结果不占命令排队名额、等锁不设期限，同时到达的一批不会因排队而丢。

use super::super::{unwind, LivecellRuntime, PageState, RuntimeError, RuntimeInner};
use super::page::{Callback, InfoRun};
use super::streams::PageStreams;
use super::{TopicMessage, Turn};
use crate::live::{AsyncLoad, EventOutput};
use crate::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use crate::sync::{lock, Mutex};
use crate::StreamItem;
use std::sync::Arc;
use tokio::task::AbortHandle;
use tokio::time::Instant;

/// 一页上还在后台执行的加载与流。页面摘除或 page 状态释放时取消，future 与流不比页面活得久。
#[derive(Default)]
pub(in crate::runtime) struct PageLoads {
    tasks: Vec<AbortHandle>,
    /// 加载结果渲染时本页还没有 WebSocket 接收推送，这份变化要在下一次 connect 回执里补上。
    unsent: bool,
    pub(super) mailbox: Arc<Mailbox>,
    pub(super) streams: PageStreams,
}

impl PageLoads {
    pub(in crate::runtime) fn abort(&mut self) {
        for task in self.tasks.drain(..) {
            task.abort();
        }
        self.streams.abort();
    }

    /// 没抢到收件箱认领的任务立即结束，持认领的任务清空收件箱后才结束：全部结束即全部结果已交给 `info`。
    /// 流不算在内，订阅通常不结束。
    fn is_running(&self) -> bool {
        self.tasks.iter().any(|task| !task.is_finished())
    }

    pub(in crate::runtime) fn is_unsent(&self) -> bool {
        self.unsent
    }

    pub(in crate::runtime) fn mark_sent(&mut self) {
        self.unsent = false;
    }

    fn mark_unsent(&mut self) {
        self.unsent = true;
    }
}

impl Drop for PageLoads {
    fn drop(&mut self) {
        self.abort();
    }
}

/// 收件箱里的一项：加载结果、一条流的元素，或本页流丢了元素后的落后标记；流元素带着该流的未消费计数，取走时减一。
pub(super) enum Arrival {
    Load(TopicMessage),
    Stream(StreamItem, Option<Arc<AtomicUsize>>),
    /// 本页至少一条流丢了元素：本批不交给组件，直接回一帧 `topic_lagged` 让客户端重拉整页。
    Lagged,
}

/// 已完成、还没交给组件的结果。`draining` 保证同一时刻只有一个任务在等页锁并清空它。
#[derive(Default)]
pub(in crate::runtime) struct Mailbox {
    arrived: Mutex<Vec<Arrival>>,
    draining: AtomicBool,
}

impl Mailbox {
    pub(super) fn push(&self, arrival: Arrival) {
        lock(&self.arrived).push(arrival);
    }

    pub(super) fn take(&self) -> Vec<Arrival> {
        let taken = std::mem::take(&mut *lock(&self.arrived));
        for arrival in &taken {
            if let Arrival::Stream(_, Some(pending)) = arrival {
                pending.fetch_sub(1, Ordering::AcqRel);
            }
        }
        taken
    }

    pub(super) fn is_empty(&self) -> bool {
        lock(&self.arrived).is_empty()
    }

    pub(super) fn claim(&self) -> bool {
        !self.draining.swap(true, Ordering::AcqRel)
    }

    /// 放下认领之后再复查：认领者清空之后、放下之前到达的结果没有别的任务会来取。
    /// 放行用 swap 而非 store：认领与放行是同一位上的两次 RMW，在修改序里有确定位置。
    pub(super) fn release_and_drained(&self) -> bool {
        self.draining.swap(false, Ordering::AcqRel);
        self.is_empty()
    }
}

impl LivecellRuntime {
    /// 在 page 登记进 page 表的同一把锁内调用：完成得再快的加载也只会在登记之后查到这一页。
    pub(in crate::runtime) fn start_page_work(
        &self,
        page: &str,
        state: &mut PageState,
        loads: Vec<AsyncLoad>,
    ) {
        let mailbox = Arc::clone(&state.loads.mailbox);
        state.loads.tasks = loads
            .into_iter()
            .map(|load| {
                let runtime = self.clone();
                let page = page.to_string();
                let mailbox = Arc::clone(&mailbox);
                tokio::spawn(async move { runtime.complete_load(page, load, mailbox).await })
                    .abort_handle()
            })
            .collect();
        self.reconcile_streams(page, state);
    }

    /// 等本页全部加载交给 `info` 后按当前状态整页渲染；检查之间放开页锁，交付任务才拿得到它。
    pub(crate) async fn loaded_html(&self, page: &str) -> Result<String, RuntimeError> {
        loop {
            let cell = self
                .inner
                .pages
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(page)
                .cloned()
                .ok_or(RuntimeError::PageNotFound)?;
            let mut state = cell.lock().await;
            state.ensure_live()?;
            if !state.loads.is_running() {
                return Ok(self.render_published_html(page, &mut state).await?.0);
            }
            drop(state);
            tokio::task::yield_now().await;
        }
    }

    async fn complete_load(&self, page: String, load: AsyncLoad, mailbox: Arc<Mailbox>) {
        let AsyncLoad { key, future } = load;
        let payload = match unwind::guarded(future).await {
            Ok(Ok(payload)) => payload,
            Ok(Err(error)) => {
                self.inner.record_load_drop(1);
                tracing::warn!(target: "kxed::livecell", page = %page, key = %key, error = %error, "livecell async load result does not serialize; the page keeps its current state");
                return;
            }
            Err(_) => {
                self.inner.record_load_drop(1);
                tracing::error!(target: "kxed::livecell", page = %page, key = %key, "livecell async load panicked; the page keeps its current state");
                return;
            }
        };
        mailbox.push(Arrival::Load(TopicMessage::new("", key, payload)));
        self.drain_mailbox(&page, &mailbox).await;
    }

    /// 流任务不自己交付：交付时的对账可能停掉这条流，交给独立任务，停流不会截断进行中的渲染。
    pub(super) fn arrive(&self, page: &str, mailbox: &Arc<Mailbox>, arrival: Arrival) {
        mailbox.push(arrival);
        let (runtime, page, mailbox) = (self.clone(), page.to_string(), Arc::clone(mailbox));
        tokio::spawn(async move { runtime.drain_mailbox(&page, &mailbox).await });
    }

    /// 收件箱由单一认领者清空；释放认领后再复查，见 `Mailbox::release_and_drained`。
    async fn drain_mailbox(&self, page: &str, mailbox: &Mailbox) {
        while mailbox.claim() {
            if !self.deliver_loads(page, mailbox).await || mailbox.release_and_drained() {
                return;
            }
        }
    }

    /// 页面已移出 page 表时这一批没有消费者：取空并结束投递，否则收件箱永远非空，认领会一直空转。
    async fn deliver_loads(&self, page: &str, mailbox: &Mailbox) -> bool {
        let cell = self
            .inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(page)
            .cloned();
        let Some(cell) = cell else {
            mailbox.take();
            return false;
        };
        let mut state = Turn::queue(&cell).acquire().await;
        let arrivals = mailbox.take();
        if state.retired || arrivals.is_empty() {
            return true;
        }
        let viewer = state.viewer.clone();
        match self.authorize_page(&cell, &viewer).await {
            Ok(()) => {}
            Err(RuntimeError::Forbidden) => {
                self.retire_after_info(page, &mut state).await;
                return true;
            }
            Err(error) => {
                self.inner.record_load_drop(arrivals.len());
                tracing::warn!(target: "kxed::livecell", page = %page, error = %error, dropped = arrivals.len(), "livecell async load results were dropped because the page authorization check failed");
                return true;
            }
        }
        let mut merged: Option<EventOutput> = None;
        let mut views = crate::AssetCollector::new();
        if arrivals
            .iter()
            .any(|arrival| matches!(arrival, Arrival::Lagged))
        {
            self.inner.notify_page_lagged(&state.session, page);
            self.reconcile_streams(page, &mut state);
            return true;
        }
        for arrival in arrivals {
            let deadline = Instant::now() + self.inner.config.command_timeout;
            let callback = match &arrival {
                Arrival::Load(message) => Callback::Info(message),
                Arrival::Stream(item, _) => Callback::Stream(item.clone()),
                Arrival::Lagged => continue,
            };
            match self
                .run_info(page, &mut state, callback, deadline, &mut views)
                .await
            {
                InfoRun::Output(output) => merged = Some(merge(merged, *output)),
                InfoRun::Rejected => {}
                InfoRun::Retired => return true,
            }
        }
        match merged {
            Some(output) => {
                self.inner.note_unsent_load(page, &mut state);
                self.send_info_output(page, &mut state, output, views.finish())
                    .await;
            }
            None => self.reconcile_streams(page, &mut state),
        }
        true
    }
}

/// 一批结果合成一次输出：任一条要整页渲染就渲染一次，局部 effect、资产、通知与新启动的流按到达顺序保留。
fn merge(merged: Option<EventOutput>, next: EventOutput) -> EventOutput {
    let Some(mut merged) = merged else {
        return next;
    };
    merged.effects.extend(next.effects);
    merged.assets.extend(&next.assets);
    merged.retained_assets.extend(&next.retained_assets);
    merged.appended.extend(next.appended);
    merged.notifications.extend(next.notifications);
    merged.streams.extend(next.streams);
    merged.render_page |= next.render_page;
    merged
}

impl RuntimeInner {
    /// 与 connect 同在页锁内判定：connect 订阅推送通道与登记连接都在持页锁时完成，两边不会互相错过。
    fn note_unsent_load(&self, page: &str, state: &mut PageState) {
        let connected = self
            .sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&state.session)
            .and_then(|session| session.pages.get(page))
            .is_some_and(|lease| lease.active_connections > 0);
        if !connected {
            state.loads.mark_unsent();
        }
    }

    fn record_load_drop(&self, count: usize) {
        self.counters
            .async_load_drop
            .fetch_add(count as u64, Ordering::Relaxed);
    }

    /// 一批页面错过事件：各自连接回一条落后标记，客户端按 `topic_lagged` 重新拉取整页。
    pub(in crate::runtime) fn notify_lagged_pages(
        &self,
        targets: std::collections::HashMap<String, std::collections::HashSet<String>>,
    ) {
        let sessions = self.sessions.read().unwrap_or_else(|e| e.into_inner());
        for (session, pages) in targets {
            if let Some(state) = sessions.get(&session) {
                state.channel.send_lagged(pages);
            }
        }
    }

    /// 本页的流丢了元素：给本页连接一条落后标记，客户端按 `topic_lagged` 重新拉取整页。
    pub(super) fn notify_page_lagged(&self, session: &str, page: &str) {
        let targets = [(session.to_string(), [page.to_string()].into())].into();
        self.notify_lagged_pages(targets);
    }
}
