//! 收 `kxed::livecell` 的写入日志，用例据此断言写了哪些动作与对象。

use std::sync::{Arc, LazyLock, Mutex};
use tracing::dispatcher::DefaultGuard;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Dispatch, Event, Metadata, Subscriber};

/// 一条 `Fly ops page write` 日志的 `action` 与 `targets`。
pub(crate) type Write = (String, String);

#[derive(Clone, Default)]
pub(crate) struct Writes(Arc<Mutex<Vec<Write>>>);

impl Writes {
    /// 装成当前线程的默认订阅者，guard 丢弃前的日志都收进来。
    pub(crate) fn capture() -> (Self, DefaultGuard) {
        LazyLock::force(&ANCHOR);
        let writes = Self::default();
        let guard = tracing::dispatcher::set_default(&Dispatch::new(writes.clone()));
        (writes, guard)
    }

    pub(crate) fn taken(&self) -> Vec<Write> {
        self.0.lock().unwrap().clone()
    }
}

/// 常驻一个 dispatcher，并行的无订阅者测试就不会把 callsite 的 interest 缓存成 never。
static ANCHOR: LazyLock<Dispatch> = LazyLock::new(|| Dispatch::new(Writes::default()));

#[derive(Default)]
struct Fields {
    message: String,
    action: String,
    targets: String,
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        let slot = match field.name() {
            "message" => &mut self.message,
            "action" => &mut self.action,
            "targets" => &mut self.targets,
            _ => return,
        };
        *slot = value.to_owned();
    }
}

impl Subscriber for Writes {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "kxed::livecell"
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        if fields.message == "Fly ops page write" {
            let write = (fields.action, fields.targets);
            self.0.lock().unwrap().push(write);
        }
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}
