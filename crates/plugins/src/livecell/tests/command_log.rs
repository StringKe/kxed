use crate::livecell::{handle_detached, CommandTasks};
use kxed_livecell::{
    ClientKind, ClientMessage, ComponentCall, ComponentEvent, ComponentUpdate, EventCtx,
    LiveComponent, LiveError, LivecellLimits, LivecellRuntime, RenderCtx, RenderSsr, Viewer,
    PROTOCOL_VERSION,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Event, Metadata, Subscriber};

const SECRET: &str = "postgres://app:hunter2@db.internal:5432/app refused";

struct Failing;

impl LiveComponent for Failing {
    async fn event(
        &mut self,
        event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> kxed_livecell::LiveResult {
        match event.target.as_str() {
            "reject" => Err(LiveError::invalid("标题不能为空").with_source(SECRET)),
            _ => Err(LiveError::internal(SECRET)),
        }
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        "failing"
    }
}

#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<Vec<String>>>);

impl Visit for Warnings {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let entry = format!("{}={value:?}", field.name());
        self.0.lock().unwrap().push(entry);
    }
}

impl Subscriber for Warnings {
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
        event.record(&mut self.clone());
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

async fn send(message: impl FnOnce(&kxed_livecell::MountedPage) -> ClientMessage) -> String {
    let runtime = LivecellRuntime::with_limits(LivecellLimits::default()).unwrap();
    runtime.page("/failing", || Failing).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/failing", None, viewer.clone())
        .await
        .unwrap();
    let warnings = Warnings::default();
    let guard = tracing::subscriber::set_default(warnings.clone());
    kxed_core::testing::pin_callsite_interest();
    let commands = CommandTasks::default();
    let command = runtime.check_command(message(&mounted)).unwrap();
    let response = handle_detached(&runtime, &commands, command, &viewer)
        .await
        .unwrap();
    drop(guard);
    let wire = String::from_utf8(response.bytes).unwrap();
    assert!(!wire.contains("hunter2"), "{wire}");
    let logged = warnings.0.lock().unwrap().join(" ");
    logged
}

fn message(mounted: &kxed_livecell::MountedPage) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "log".to_string(),
        kind: ClientKind::Event,
        target: "$batch".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    }
}

#[tokio::test]
async fn a_terminal_component_error_logs_its_detail_on_the_host() {
    let logged = send(|mounted| ClientMessage {
        calls: vec![ComponentCall {
            method: "save".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        ..message(mounted)
    })
    .await;
    assert!(logged.contains("hunter2"), "{logged}");
    assert!(logged.contains("component_internal"), "{logged}");
}

#[tokio::test]
async fn an_invalid_component_error_is_not_a_warning() {
    let logged = send(|mounted| ClientMessage {
        calls: vec![ComponentCall {
            method: "reject".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        ..message(mounted)
    })
    .await;
    assert!(logged.is_empty(), "{logged}");
}

#[tokio::test]
async fn repeated_component_errors_are_logged_once_per_window() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits::default()).unwrap();
    runtime.page("/failing", || Failing).unwrap();
    let viewer = Viewer::anonymous();
    let commands = CommandTasks::default();
    let (warnings, guard) = crate::livecell::warn_count::WarnCount::install();
    for index in 0..3 {
        let mounted = runtime
            .mount("/failing", None, viewer.clone())
            .await
            .unwrap();
        let failing = ClientMessage {
            event_id: format!("log-{index}"),
            calls: vec![ComponentCall {
                method: "save".to_string(),
                params: Vec::new(),
                metadata: json!({}),
            }],
            ..message(&mounted)
        };
        let failing = runtime.check_command(failing).unwrap();
        handle_detached(&runtime, &commands, failing, &viewer)
            .await
            .unwrap();
    }
    drop(guard);
    assert_eq!(warnings.count(), 1);
}

/// 已落地的字段写入不因组件 `Err` 撤销，命令也不失败；原因只能靠日志找回。
#[tokio::test]
async fn a_component_error_after_a_written_field_update_is_logged() {
    let logged = send(|mounted| ClientMessage {
        updates: vec![ComponentUpdate {
            path: "field:note".to_string(),
            value: json!("draft"),
            part: None,
        }],
        ..message(mounted)
    })
    .await;
    assert!(logged.contains("hunter2"), "{logged}");
}

#[tokio::test]
async fn repeated_written_field_failures_are_logged_once_per_window() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits::default()).unwrap();
    runtime.page("/failing", || Failing).unwrap();
    let viewer = Viewer::anonymous();
    let commands = CommandTasks::default();
    let mounted = runtime
        .mount("/failing", None, viewer.clone())
        .await
        .unwrap();
    let (warnings, guard) = crate::livecell::warn_count::WarnCount::install();
    for index in 0..3_u64 {
        let update = ClientMessage {
            event_id: format!("written-{index}"),
            revision: mounted.revision + index,
            updates: vec![ComponentUpdate {
                path: "field:note".to_string(),
                value: json!(index),
                part: None,
            }],
            ..message(&mounted)
        };
        let update = runtime.check_command(update).unwrap();
        let response = handle_detached(&runtime, &commands, update, &viewer)
            .await
            .unwrap();
        assert!(response.response.error.is_none(), "{response:?}");
    }
    drop(guard);
    assert_eq!(warnings.count(), 1);
}
