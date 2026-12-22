use super::{effective_generation, CronDeclarations, CronRegistrar};
use crate::task::{NormalTask, TaskCtx, TaskMode, TaskService, TaskSettings, TaskSpec};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LabelledCronTask;

impl TaskSpec for LabelledCronTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 98_761;
    const NAME: &'static str = "dsl_test.labelled_cron";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for LabelledCronTask {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn the_build_time_is_the_generation_unless_configured() {
    assert_eq!(effective_generation(0, 1_790_000_000), 1_790_000_000);
    assert_eq!(effective_generation(7, 1_790_000_000), 7);
    assert_eq!(effective_generation(0, 0), 0);
}

#[tokio::test]
async fn registrar_propagates_label_and_description_to_cron_schedule_page() {
    let service = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    service.register_normal::<LabelledCronTask>().unwrap();

    let mut registrar = CronRegistrar::default();
    registrar
        .daily_at(9, 0, LabelledCronTask)
        .named("morning_sync")
        .label("每日同步")
        .description("每天早上 9 点同步业务数据");
    registrar
        .hourly_at(30, LabelledCronTask)
        .named("plain_sync");

    let mut declarations = CronDeclarations::default();
    let errors = declarations.apply_registrar(registrar);
    assert!(errors.is_empty(), "{errors:?}");

    declarations
        .apply_to(Some(service.clone()), 1)
        .await
        .unwrap();

    let page = service
        .cron_schedule_page(Some(LabelledCronTask::NAME), None, 10)
        .await
        .unwrap();
    let morning = page
        .rows
        .iter()
        .find(|row| row.info.name.as_deref() == Some("morning_sync"))
        .expect("morning_sync row exists");
    assert_eq!(morning.info.label.as_deref(), Some("每日同步"));
    assert_eq!(
        morning.info.description.as_deref(),
        Some("每天早上 9 点同步业务数据")
    );

    let plain = page
        .rows
        .iter()
        .find(|row| row.info.name.as_deref() == Some("plain_sync"))
        .expect("plain_sync row exists");
    assert_eq!(plain.info.label, None);
    assert_eq!(plain.info.description, None);

    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn apply_to_skips_registration_when_scheduling_disabled_and_keeps_display() {
    let settings = TaskSettings {
        scheduling_enabled: false,
        ..TaskSettings::default()
    };
    let service = Arc::new(TaskService::new(settings).unwrap());
    service.register_normal::<LabelledCronTask>().unwrap();

    let mut registrar = CronRegistrar::default();
    registrar
        .every_seconds(1, LabelledCronTask)
        .named("morning_sync")
        .label("每日同步")
        .description("web 角色仅展示不注册");

    let mut declarations = CronDeclarations::default();
    let errors = declarations.apply_registrar(registrar);
    assert!(errors.is_empty(), "{errors:?}");

    declarations
        .apply_to(Some(service.clone()), 1)
        .await
        .expect("disabled scheduling must skip registration cleanly without NoScheduler");

    let listed = service
        .cron_schedules::<LabelledCronTask>(None, 10)
        .await
        .unwrap();
    assert!(listed.is_empty());
    assert_eq!(
        service.cron_display(LabelledCronTask::NAME, Some("morning_sync")),
        (
            Some("每日同步".to_owned()),
            Some("web 角色仅展示不注册".to_owned()),
        )
    );

    service.shutdown().await.unwrap();
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HeartbeatCronTask {
    fail: bool,
    suppress: bool,
}

impl TaskSpec for HeartbeatCronTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 98_762;
    const NAME: &'static str = "dsl_test.heartbeat_cron";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for HeartbeatCronTask {
    async fn run(self, ctx: &TaskCtx) -> Result<(), String> {
        if let Some(done) = ctx
            .app
            .state::<tokio::sync::mpsc::UnboundedSender<&'static str>>()
        {
            let tag = if self.fail {
                "fail"
            } else if self.suppress {
                "suppress"
            } else {
                "ok"
            };
            let _ = done.send(tag);
        }
        if self.suppress {
            ctx.suppress_heartbeat();
            assert!(ctx.is_heartbeat_suppressed());
        }
        if self.fail {
            Err("boom".into())
        } else {
            Ok(())
        }
    }
}

#[derive(Default)]
struct CronFieldCollector(std::collections::BTreeMap<String, String>);

impl tracing::field::Visit for CronFieldCollector {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").trim_matches('"').to_owned(),
        );
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
}

#[derive(Clone, Default)]
struct CronHeartbeatCapture {
    events: Arc<std::sync::Mutex<Vec<std::collections::BTreeMap<String, String>>>>,
}

impl tracing::Subscriber for CronHeartbeatCapture {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target() == "kxed::cron::heartbeat"
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if event.metadata().target() != "kxed::cron::heartbeat" {
            return;
        }
        let mut collector = CronFieldCollector::default();
        event.record(&mut collector);
        self.events.lock().expect("lock events").push(collector.0);
    }

    fn enter(&self, _span: &tracing::span::Id) {}
    fn exit(&self, _span: &tracing::span::Id) {}
}

#[tokio::test]
async fn registrar_registers_heartbeat_and_emits_only_on_unsuppressed_success_with_app_slug() {
    use kxed_core::plugin::AppState;
    use kxed_core::ConfigLoader;

    let capture = CronHeartbeatCapture::default();
    let _guard = tracing::subscriber::set_default(capture.clone());

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<&'static str>();
    let repo = ConfigLoader::testing()
        .with_override("app.slug", "gw_billing")
        .unwrap()
        .load()
        .unwrap();
    let state = AppState::default();
    state.insert("test", repo).unwrap();
    state.insert("test", tx).unwrap();

    let service = Arc::new(TaskService::with_app_state(TaskSettings::default(), state).unwrap());
    service.register_normal::<HeartbeatCronTask>().unwrap();

    let mut registrar = CronRegistrar::default();
    registrar
        .every_seconds(
            1,
            HeartbeatCronTask {
                fail: false,
                suppress: false,
            },
        )
        .named("ok_hb")
        .heartbeat("billing-sync");
    registrar
        .every_seconds(
            1,
            HeartbeatCronTask {
                fail: false,
                suppress: true,
            },
        )
        .named("suppressed_hb")
        .heartbeat("suppressed-sync");
    registrar
        .every_seconds(
            1,
            HeartbeatCronTask {
                fail: true,
                suppress: false,
            },
        )
        .named("fail_hb")
        .heartbeat("failing-sync");

    let mut declarations = CronDeclarations::default();
    let errors = declarations.apply_registrar(registrar);
    assert!(errors.is_empty(), "{errors:?}");
    declarations
        .apply_to(Some(service.clone()), 1)
        .await
        .unwrap();

    let page = service
        .cron_schedule_page(Some(HeartbeatCronTask::NAME), None, 10)
        .await
        .unwrap();
    for (name, slug) in [
        ("ok_hb", "billing-sync"),
        ("suppressed_hb", "suppressed-sync"),
        ("fail_hb", "failing-sync"),
    ] {
        let id = page
            .rows
            .iter()
            .find(|row| row.info.name.as_deref() == Some(name))
            .expect(name)
            .info
            .id;
        assert_eq!(service.cron_heartbeat(id).as_deref(), Some(slug));
    }

    // 等待三个计划至少各执行一轮，再优雅关闭以确保全部终态结算完成。
    let mut seen = std::collections::HashSet::new();
    while seen.len() < 3 {
        if let Some(tag) = rx.recv().await {
            seen.insert(tag);
        }
    }
    service.shutdown().await.unwrap();

    let events = capture.events.lock().expect("lock events");
    assert!(
        !events.is_empty(),
        "expected at least one billing-sync heartbeat event"
    );
    for ev in events.iter() {
        assert_eq!(ev.get("service").map(String::as_str), Some("gw_billing"));
        assert_eq!(
            ev.get("heartbeat").map(String::as_str),
            Some("billing-sync"),
            "suppressed or failed cron task must never emit heartbeat: {ev:?}"
        );
        assert_eq!(ev.get("status").map(String::as_str), Some("info"));
        assert_eq!(ev.get("message").map(String::as_str), Some("heartbeat"));
    }
}
