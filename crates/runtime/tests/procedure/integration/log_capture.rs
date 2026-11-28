use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Level, Metadata, Subscriber};

pub type Fields = BTreeMap<String, String>;

/// 只收 `kxed_procedure` 写出的、级别不低于 `level` 的日志，按字段名记录。
#[derive(Clone)]
pub struct Logs {
    level: Level,
    entries: Arc<Mutex<Vec<Fields>>>,
}

impl Logs {
    pub fn at(level: Level) -> Self {
        Self {
            level,
            entries: Arc::default(),
        }
    }

    pub fn entries(&self) -> Vec<Fields> {
        self.entries.lock().unwrap().clone()
    }
}

struct Visitor(Fields);

impl Visit for Visitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_runtime::procedure") && *metadata.level() <= self.level
    }

    fn event(&self, event: &tracing::Event<'_>) {
        let mut visitor = Visitor(Fields::new());
        event.record(&mut visitor);
        self.entries.lock().unwrap().push(visitor.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}
