use std::sync::LazyLock;
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Dispatch, Event, Metadata, Subscriber};

struct Anchor;

impl Subscriber for Anchor {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        false
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

static ANCHOR: LazyLock<Dispatch> = LazyLock::new(|| Dispatch::new(Anchor));

/// 用 scoped subscriber 断言日志的测试在装上 subscriber 后调用。tracing-core 在只登记 1 个活 dispatcher 时
/// 按调用线程自己的默认订阅者计算新 callsite 的 interest，并行的无订阅者测试会把它缓存成 never；
/// 常驻一个对全部 callsite 回 sometimes 的 dispatcher，让 interest 始终按全部活 dispatcher 合并计算。
pub fn pin_callsite_interest() {
    LazyLock::force(&ANCHOR);
}
