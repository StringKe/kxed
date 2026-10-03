use parking_lot::Mutex;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

pub(crate) type Fields = HashMap<String, String>;

/// 一条被捕获的事件：自身字段与从外到内的 span 链（名字与字段）。
#[derive(Clone, Debug)]
pub(crate) struct CapturedEvent {
    pub(crate) level: Level,
    pub(crate) fields: Fields,
    pub(crate) spans: Vec<(String, Fields)>,
}

thread_local! {
    static SPAN_STACK: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// 记录事件字段与所在 span 链的 subscriber，用于断言日志带上 request id 与 trace id。
/// span 栈按线程保存，只适合配合 `set_default` 在单线程 runtime 里使用。
pub(crate) struct Capture {
    spans: Mutex<HashMap<u64, (String, Fields)>>,
    next: AtomicU64,
    events: Arc<Mutex<Vec<CapturedEvent>>>,
}

impl Capture {
    pub(crate) fn new() -> (Self, Arc<Mutex<Vec<CapturedEvent>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let capture = Self {
            spans: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
            events: events.clone(),
        };
        (capture, events)
    }
}

struct FieldVisitor<'a>(&'a mut Fields);

impl Visit for FieldVisitor<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

impl Subscriber for Capture {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut fields = Fields::new();
        attributes.record(&mut FieldVisitor(&mut fields));
        let name = attributes.metadata().name().to_owned();
        self.spans.lock().insert(id, (name, fields));
        Id::from_u64(id)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        if let Some((_, fields)) = self.spans.lock().get_mut(&span.into_u64()) {
            values.record(&mut FieldVisitor(fields));
        }
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::new();
        event.record(&mut FieldVisitor(&mut fields));
        let spans = SPAN_STACK.with(|stack| {
            let known = self.spans.lock();
            stack
                .borrow()
                .iter()
                .filter_map(|id| known.get(id).cloned())
                .collect()
        });
        self.events.lock().push(CapturedEvent {
            level: *event.metadata().level(),
            fields,
            spans,
        });
    }

    fn enter(&self, span: &Id) {
        SPAN_STACK.with(|stack| stack.borrow_mut().push(span.into_u64()));
    }

    fn exit(&self, span: &Id) {
        SPAN_STACK.with(|stack| {
            let mut stack = stack.borrow_mut();
            if let Some(position) = stack.iter().rposition(|id| *id == span.into_u64()) {
                stack.remove(position);
            }
        });
    }
}

/// 只统计某一级别事件条数的 subscriber，用于证明对端问题不产生 ERROR 或 WARN。
pub(crate) struct EventCount {
    level: Level,
    count: Arc<AtomicUsize>,
}

impl EventCount {
    pub(crate) fn at(level: Level) -> (Self, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        (
            Self {
                level,
                count: count.clone(),
            },
            count,
        )
    }
}

impl Subscriber for EventCount {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == self.level
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {
        self.count.fetch_add(1, Ordering::SeqCst);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}
