use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

static HOOK_PAYLOADS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[derive(Clone, Default)]
pub struct Logs(Arc<Mutex<Vec<BTreeMap<String, String>>>>);

impl Logs {
    /// 应用自己的 hook 先于框架 hook 安装；被兜住的 Task panic 不应带着 payload 到达它。
    pub fn install() -> Self {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let payload = info.payload_as_str().unwrap_or_default().to_owned();
            HOOK_PAYLOADS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(payload);
            previous(info);
        }));
        kxed_core::install_handler_panic_hook();
        let logs = Self::default();
        tracing::subscriber::set_global_default(logs.clone()).unwrap();
        logs
    }

    pub fn verify(&self) {
        let logs = self.0.lock().unwrap();
        assert_eq!(logs.len(), 9);
        for (phase, expected) in [("normal", 4), ("map", 3), ("reduce", 2)] {
            assert_eq!(
                logs.iter()
                    .filter(|fields| fields["phase"] == phase)
                    .count(),
                expected
            );
        }
        for fields in logs.iter() {
            assert_eq!(
                fields.keys().map(String::as_str).collect::<Vec<_>>(),
                [
                    "kind", "location", "message", "mode", "name", "phase", "task_id"
                ]
            );
            assert_eq!(fields["message"], "Task panicked");
            assert!(fields["name"].starts_with("test.observed-"));
            assert!(fields["kind"].parse::<u16>().unwrap() >= 44_321);
            assert!(!fields["task_id"].is_empty());
            assert!(fields["location"].contains("panics.rs"), "{fields:?}");
        }
        let payloads = HOOK_PAYLOADS.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            payloads
                .iter()
                .all(|payload| !payload.contains("intentional")),
            "Task panic payload reached the process panic hook: {payloads:?}"
        );
    }
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() == &tracing::Level::ERROR
            && metadata.target().starts_with("kxed_runtime::task::")
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}
