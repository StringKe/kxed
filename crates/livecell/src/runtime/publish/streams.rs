//! 组件流的对账与推进：`streams()` 声明的流按 key 对账，`start_stream` 的流只跑一次。每条流在收件箱里至多 [`STREAM_INBOX`] 个未消费元素，满时丢弃该流、把本页标记为落后，随后按声明重开。

use super::super::{LivecellRuntime, PageState, unwind};
use super::load::{Arrival, Mailbox};
use crate::live::StreamSource;
use crate::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use crate::{LiveErrorKind, LiveStream, StreamItem, StreamSpec, Viewer};
use futures_util::StreamExt;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tokio::task::AbortHandle;

/// 每条流在本页收件箱里未消费元素的上限。
pub(crate) const STREAM_INBOX: usize = 32;

/// 本页在跑的流：声明的流按 key 登记，一次性的流只留取消句柄。
#[derive(Default)]
pub(in crate::runtime) struct PageStreams {
    declared: BTreeMap<String, Running>,
    once: Vec<AbortHandle>,
}

struct Running {
    task: AbortHandle,
    /// 因收件箱满或 `unavailable` 结束：下次对账时按声明重开。正常结束或被拒绝的流留在表里，key 消失前不重开。
    reopen: Arc<AtomicBool>,
}

impl PageStreams {
    pub(super) fn abort(&mut self) {
        for (_, running) in std::mem::take(&mut self.declared) {
            running.task.abort();
        }
        for task in self.once.drain(..) {
            task.abort();
        }
    }
}

impl LivecellRuntime {
    /// 按组件此刻的声明对账：新 key 启动，消失的 key 停止，仍在的 key 不动。
    pub(in crate::runtime) fn reconcile_streams(&self, page: &str, state: &mut PageState) {
        if state.retired {
            return;
        }
        let Ok(specs) = unwind::guarded_sync(|| state.component.streams()) else {
            tracing::error!(target: "kxed::livecell", page = %page, "livecell component panicked in streams(); its streams are left as they are");
            return;
        };
        let wanted: BTreeSet<&str> = specs.iter().map(StreamSpec::key).collect();
        state.loads.streams.declared.retain(|key, running| {
            let reopen = running.reopen.load(Ordering::Acquire);
            let keep = wanted.contains(key.as_str()) && !reopen;
            if !keep {
                running.task.abort();
            }
            keep
        });
        for spec in specs {
            if state.loads.streams.declared.contains_key(&spec.key) {
                continue;
            }
            let reopen = Arc::new(AtomicBool::new(false));
            let key = spec.key.clone();
            let task = self.spawn_stream(page, state, spec, Some(Arc::clone(&reopen)));
            state
                .loads
                .streams
                .declared
                .insert(key, Running { task, reopen });
        }
    }

    /// `EventCtx::start_stream` 登记的流：事件当次启动，不进对账表。
    pub(in crate::runtime) fn start_once(
        &self,
        page: &str,
        state: &mut PageState,
        specs: Vec<StreamSpec>,
    ) {
        if state.retired {
            return;
        }
        for spec in specs {
            let task = self.spawn_stream(page, state, spec, None);
            state.loads.streams.once.push(task);
        }
    }

    fn spawn_stream(
        &self,
        page: &str,
        state: &PageState,
        spec: StreamSpec,
        reopen: Option<Arc<AtomicBool>>,
    ) -> AbortHandle {
        let pump = Pump {
            runtime: self.clone(),
            page: page.to_string(),
            key: spec.key,
            mailbox: Arc::clone(&state.loads.mailbox),
            pending: Arc::new(AtomicUsize::new(0)),
            reopen,
        };
        let viewer = state.viewer.clone();
        tokio::spawn(spec.carried.run(pump.run(spec.source, viewer))).abort_handle()
    }
}

struct Pump {
    runtime: LivecellRuntime,
    page: String,
    key: String,
    mailbox: Arc<Mailbox>,
    pending: Arc<AtomicUsize>,
    reopen: Option<Arc<AtomicBool>>,
}

impl Pump {
    async fn run(self, source: StreamSource, viewer: Viewer) {
        let Some(mut stream) = self.open(source, &viewer).await else {
            return self.lagged();
        };
        while let Some(item) = stream.next().await {
            let value = match item {
                Ok(value) => value,
                Err(error) => {
                    if error.kind() == LiveErrorKind::Unavailable {
                        self.mark_reopen();
                    }
                    tracing::debug!(target: "kxed::livecell", page = %self.page, key = %self.key, error = %error, "livecell stream ended with an error");
                    return self.lagged();
                }
            };
            if self.pending.load(Ordering::Acquire) >= STREAM_INBOX {
                tracing::debug!(target: "kxed::livecell", page = %self.page, key = %self.key, "livecell stream inbox is full; the stream is dropped and the page is marked lagged");
                self.mark_reopen();
                return self.lagged();
            }
            self.pending.fetch_add(1, Ordering::AcqRel);
            let item = StreamItem::new(self.key.clone(), value);
            self.runtime.arrive(
                &self.page,
                &self.mailbox,
                Arrival::Stream(item, Some(Arc::clone(&self.pending))),
            );
        }
    }

    async fn open(&self, source: StreamSource, viewer: &Viewer) -> Option<LiveStream> {
        match source {
            StreamSource::Custom(stream) => Some(
                stream
                    .into_inner()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            ),
            StreamSource::Procedure { name, input } => {
                let runner = self.runtime.procedure_runner()?;
                match runner.stream(viewer, name, input).await {
                    Ok(stream) => Some(stream),
                    Err(error) => {
                        tracing::debug!(target: "kxed::livecell", page = %self.page, key = %self.key, procedure = name, error = %error, "livecell stream did not open");
                        None
                    }
                }
            }
        }
    }

    fn mark_reopen(&self) {
        if let Some(reopen) = &self.reopen {
            reopen.store(true, Ordering::Release);
        }
    }

    /// 流被丢弃后重开：中间的元素不补发，本页按落后处理，客户端重新拉取整页。
    fn lagged(&self) {
        self.runtime
            .arrive(&self.page, &self.mailbox, Arrival::Lagged);
    }
}
