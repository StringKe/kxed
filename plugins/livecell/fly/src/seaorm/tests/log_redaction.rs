//! 库错误原文可能带连接串、SQL 片段与字段值，Fly 的三条数据库日志路径都只记类别与错误码。

use super::super::account::warn_store_failure;
use super::super::error::commit_failure;
use crate::ResourceError;
use sea_orm::{DbErr, RuntimeErr};
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Dispatch, Event, Metadata, Subscriber};

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Fields>>>);

impl Logs {
    fn find(&self, message: &str) -> Fields {
        let entries = self.0.lock().unwrap();
        entries
            .iter()
            .find(|fields| fields.get("message").map(String::as_str) == Some(message))
            .cloned()
            .unwrap_or_else(|| panic!("no log {message:?}"))
    }
}

struct Collect<'a>(&'a mut Fields);

impl Visit for Collect<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_livecell_fly")
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::new();
        event.record(&mut Collect(&mut fields));
        self.0.lock().unwrap().push(fields);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// 常驻一个 dispatcher，并行的无订阅者测试就不会把 callsite 的 interest 缓存成 never。
static ANCHOR: LazyLock<Dispatch> = LazyLock::new(|| Dispatch::new(Logs::default()));

fn leaked() -> DbErr {
    DbErr::Conn(RuntimeErr::Internal(
        "postgres://app:secret@db/accounts".into(),
    ))
}

#[test]
fn database_logs_carry_the_kind_but_never_the_driver_text() {
    let logs = Logs::default();
    let _guard = tracing::subscriber::set_default(logs.clone());
    LazyLock::force(&ANCHOR);

    warn_store_failure(&leaked(), 0);
    let _ = commit_failure(leaked());
    let _ = ResourceError::from(DbErr::Custom("SELECT secret FROM users".into()));

    for (message, kind) in [
        ("account store query failed", "connection"),
        ("Fly database commit outcome unknown", "connection"),
        ("Fly database operation failed", "custom"),
    ] {
        let fields = logs.find(message);
        assert_eq!(fields["kind"], kind, "{message}");
        assert!(
            fields.values().all(|value| !value.contains("secret")),
            "{message}: {fields:?}"
        );
    }
}
