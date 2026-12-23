use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use tracing::field::{Field, Visit};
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

/// 用 scoped subscriber 断言日志的测试在装上 subscriber 后调用。tracing-core 在只登记 1 个活 dispatcher 时按调用线程自己的默认订阅者计算新 callsite 的 interest，并行的无订阅者测试会把它缓存成 never；
/// 常驻一个对全部 callsite 回 sometimes 的 dispatcher，让 interest 始终按全部活 dispatcher 合并计算。
pub fn pin_callsite_interest() {
    LazyLock::force(&ANCHOR);
}

/// 收下当前线程上的事件，字段按名字取；`level` 与 `target` 也在其中。
#[derive(Clone, Default)]
pub struct CapturedLogs(Arc<Mutex<Vec<BTreeMap<String, String>>>>);

impl CapturedLogs {
    /// 装成当前线程的默认 subscriber，返回值存活期间有效；被测代码要跑在同一线程（`#[tokio::test]` 缺省即是）。
    pub fn install() -> (Self, tracing::subscriber::DefaultGuard) {
        let logs = Self::default();
        let guard = tracing::subscriber::set_default(logs.clone());
        pin_callsite_interest();
        (logs, guard)
    }

    /// 消息里含 `text` 的事件，按发生顺序。
    pub fn containing(&self, text: &str) -> Vec<BTreeMap<String, String>> {
        let events = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        events
            .iter()
            .filter(|event| {
                event
                    .get("message")
                    .is_some_and(|message| message.contains(text))
            })
            .cloned()
            .collect()
    }
}

struct FieldVisitor(BTreeMap<String, String>);

impl Visit for FieldVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for CapturedLogs {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = FieldVisitor(BTreeMap::new());
        let metadata = event.metadata();
        fields
            .0
            .insert("level".into(), metadata.level().to_string());
        fields.0.insert("target".into(), metadata.target().into());
        event.record(&mut fields);
        let mut events = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        events.push(fields.0);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}
