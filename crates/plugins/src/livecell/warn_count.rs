//! 统计当前线程上输出的 WARN 条数，用来证明告警按窗口合并而不是逐次输出。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Event, Metadata, Subscriber};

#[derive(Clone, Default)]
pub(crate) struct WarnCount {
    count: Arc<AtomicUsize>,
    messages: Arc<Mutex<Vec<String>>>,
}

impl WarnCount {
    pub(crate) fn install() -> (Self, tracing::subscriber::DefaultGuard) {
        let warnings = Self::default();
        let guard = tracing::subscriber::set_default(warnings.clone());
        kxed_core::testing::pin_callsite_interest();
        (warnings, guard)
    }

    pub(crate) fn count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    pub(crate) fn joined(&self) -> String {
        self.messages
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .join(" ")
    }
}

impl Visit for WarnCount {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.messages
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!("{}={value:?}", field.name()));
    }
}

impl Subscriber for WarnCount {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::WARN
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        self.count.fetch_add(1, Ordering::SeqCst);
        event.record(&mut self.clone());
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}
