//! `MountCtx::load_async` 的后台执行：完成的结果先进本页的收件箱，由一个任务在一次页锁里逐条交给 `info`
//! 并只渲染一次。结果不占命令排队名额、等锁不设期限，同时到达的一批不会因排队而丢。

use super::super::{unwind, LivecellRuntime, PageState, RuntimeError, RuntimeInner};
use super::page::InfoRun;
use super::{TopicMessage, Turn};
use crate::live::{AsyncLoad, EventOutput};
use crate::Effect;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::task::AbortHandle;
use tokio::time::Instant;

/// 一页上还在后台执行的加载。页面摘除或 page 状态释放时取消，future 不比页面活得久。
#[derive(Default)]
pub(in crate::runtime) struct PageLoads {
    tasks: Vec<AbortHandle>,
    /// 加载结果渲染时本页还没有 WebSocket 接收推送，这份变化要在下一次 connect 回执里补上。
    unsent: bool,
}

impl PageLoads {
    pub(in crate::runtime) fn abort(&mut self) {
        for task in self.tasks.drain(..) {
            task.abort();
        }
    }

    /// 没抢到收件箱认领的任务立即结束，持认领的任务清空收件箱后才结束：全部结束即全部结果已交给 `info`。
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

/// 已完成、还没交给 `info` 的结果。`draining` 保证同一时刻只有一个任务在等页锁并清空它。
#[derive(Default)]
struct Mailbox {
    arrived: Mutex<Vec<TopicMessage>>,
    draining: AtomicBool,
}

impl Mailbox {
    fn push(&self, message: TopicMessage) {
        self.arrived
            .lock()
            .expect("Livecell load mailbox")
            .push(message);
    }

    fn take(&self) -> Vec<TopicMessage> {
        std::mem::take(&mut *self.arrived.lock().expect("Livecell load mailbox"))
    }

    fn is_empty(&self) -> bool {
        self.arrived
            .lock()
            .expect("Livecell load mailbox")
            .is_empty()
    }

    fn claim(&self) -> bool {
        !self.draining.swap(true, Ordering::AcqRel)
    }

    fn release(&self) {
        self.draining.store(false, Ordering::Release);
    }
}

impl LivecellRuntime {
    /// 在 page 登记进 page 表的同一把锁内调用：完成得再快的加载也只会在登记之后查到这一页。
    pub(in crate::runtime) fn start_loads(&self, page: &str, loads: Vec<AsyncLoad>) -> PageLoads {
        let mailbox = Arc::new(Mailbox::default());
        let tasks = loads
            .into_iter()
            .map(|load| {
                let runtime = self.clone();
                let page = page.to_string();
                let mailbox = Arc::clone(&mailbox);
                tokio::spawn(async move { runtime.complete_load(page, load, mailbox).await })
                    .abort_handle()
            })
            .collect();
        PageLoads {
            tasks,
            unsent: false,
        }
    }

    /// 等本页全部加载交给 `info` 后按当前状态整页渲染；检查之间放开页锁，交付任务才拿得到它。
    pub(crate) async fn loaded_html(&self, page: &str) -> Result<String, RuntimeError> {
        loop {
            let cell = self
                .inner
                .pages
                .lock()
                .expect("Livecell pages")
                .get(page)
                .cloned()
                .ok_or(RuntimeError::PageNotFound)?;
            let mut state = cell.lock().await;
            state.ensure_live()?;
            if !state.loads.is_running() {
                let Effect::Morph { html, .. } = self.render_published(page, &mut state).effect
                else {
                    unreachable!("a page render is a morph");
                };
                return Ok(html);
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
        mailbox.push(TopicMessage::new("", key, payload));
        // 放下认领后再看一次收件箱：认领者清空之后、放下之前到达的结果没有别的任务会来取。
        while mailbox.claim() {
            self.deliver_loads(&page, &mailbox).await;
            mailbox.release();
            if mailbox.is_empty() {
                return;
            }
        }
    }

    async fn deliver_loads(&self, page: &str, mailbox: &Mailbox) {
        let cell = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .get(page)
            .cloned();
        let Some(cell) = cell else {
            return;
        };
        let mut state = Turn::queue(&cell).acquire().await;
        let messages = mailbox.take();
        if state.retired || messages.is_empty() {
            return;
        }
        let viewer = state.viewer.clone();
        match self.authorize_page(&cell, &viewer).await {
            Ok(()) => {}
            Err(RuntimeError::Forbidden) => return self.retire_after_info(page, &mut state).await,
            Err(error) => {
                self.inner.record_load_drop(messages.len());
                tracing::warn!(target: "kxed::livecell", page = %page, error = %error, dropped = messages.len(), "livecell async load results were dropped because the page authorization check failed");
                return;
            }
        }
        let mut merged: Option<EventOutput> = None;
        for message in &messages {
            let deadline = Instant::now() + self.inner.config.command_timeout;
            match self.run_info(page, &mut state, message, deadline).await {
                InfoRun::Output(output) => merged = Some(merge(merged, *output)),
                InfoRun::Rejected => {}
                InfoRun::Retired => return,
            }
        }
        if let Some(output) = merged {
            self.inner.note_unsent_load(page, &mut state);
            self.send_info_output(page, &mut state, output);
        }
    }
}

/// 一批结果合成一次输出：任一条要整页渲染就渲染一次，局部 effect、资产与通知按到达顺序保留。
fn merge(merged: Option<EventOutput>, next: EventOutput) -> EventOutput {
    let Some(mut merged) = merged else {
        return next;
    };
    merged.effects.extend(next.effects);
    merged.assets.extend(&next.assets);
    merged.retained_assets.extend(&next.retained_assets);
    merged.appended.extend(next.appended);
    merged.notifications.extend(next.notifications);
    merged.render_page |= next.render_page;
    merged
}

impl RuntimeInner {
    /// 与 connect 同在页锁内判定：connect 订阅推送通道与登记连接都在持页锁时完成，两边不会互相错过。
    fn note_unsent_load(&self, page: &str, state: &mut PageState) {
        let connected = self
            .sessions
            .lock()
            .expect("Livecell sessions")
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
}
