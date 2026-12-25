//! `Ws::filter_outbound` 的回调槽：连接与它加入的每个 topic 成员共用一份，扇出在写入这条连接的队列前同步读它。

use arc_swap::ArcSwapOption;
use kxed_core::WsFrame;
use kxed_core::http::ws::Utf8Bytes;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

pub(crate) type FilterFn = Arc<dyn Fn(&str, WsFrame) -> Option<WsFrame> + Send + Sync>;

struct Installed(FilterFn);

#[derive(Default)]
pub(crate) struct OutboundFilter(ArcSwapOption<Installed>);

pub(crate) enum Filtered {
    Write(WsFrame),
    Dropped,
    Panicked,
}

impl OutboundFilter {
    pub(crate) fn install(&self, filter: FilterFn) {
        self.0.store(Some(Arc::new(Installed(filter))));
    }

    pub(crate) fn is_installed(&self) -> bool {
        self.0.load().is_some()
    }

    /// 回调 panic 不能中断给其他成员的扇出，按丢弃处理，由调用方计数。
    pub(crate) fn apply(&self, topic: &str, text: &Utf8Bytes) -> Option<Filtered> {
        let installed = self.0.load_full()?;
        let frame = WsFrame::Text(text.clone());
        Some(
            match catch_unwind(AssertUnwindSafe(|| (installed.0)(topic, frame))) {
                Ok(Some(frame)) => Filtered::Write(frame),
                Ok(None) => Filtered::Dropped,
                Err(_) => Filtered::Panicked,
            },
        )
    }
}
