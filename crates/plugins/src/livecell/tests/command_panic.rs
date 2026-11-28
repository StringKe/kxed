use super::cancel::TaskScope;
use crate::livecell::commands::spawn_tracked;
use kxed_core::plugin::PluginTasks;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{LivecellLimits, LivecellRuntime, RuntimeError};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Event, Level, Metadata, Subscriber};

#[derive(Clone, Default)]
struct Errors(Arc<Mutex<Vec<String>>>);

impl Visit for Errors {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0
            .lock()
            .unwrap()
            .push(format!("{}={value:?}", field.name()));
    }
}

impl Subscriber for Errors {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::ERROR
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

fn framework_bug() -> Result<(), RuntimeError> {
    panic!("framework bug after the caller left")
}

#[tokio::test]
async fn a_command_panicking_after_its_caller_left_is_logged_without_failing_the_plugin() {
    let mut running = PluginHarness::new().plugin(TaskScope).boot().await.unwrap();
    let tasks = running.require_state::<PluginTasks>().unwrap();
    let runtime = LivecellRuntime::with_limits(LivecellLimits::default()).unwrap();
    let (entered, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let (parked, gate) = (entered.clone(), release.clone());
    let errors = Errors::default();
    let guard = tracing::subscriber::set_default(errors.clone());
    kxed_core::testing::pin_callsite_interest();

    let command = spawn_tracked(
        &runtime,
        &tasks,
        Box::pin(async move {
            parked.notify_one();
            gate.notified().await;
            framework_bug()
        }),
    );
    tokio::select! {
        result = command => panic!("the command must stay parked: {result:?}"),
        () = entered.notified() => {}
    }
    release.notify_one();
    running.shutdown().await.unwrap();
    drop(guard);

    let logged = errors.0.lock().unwrap().join(" ");
    assert!(
        logged.contains("panicked after its caller left"),
        "{logged}"
    );
}
