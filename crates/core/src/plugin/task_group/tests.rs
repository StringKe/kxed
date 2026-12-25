use super::MANAGED_TASK_CAPACITY;
use crate::plugin::{Plugin, PluginError, PluginManager, PluginResult, PluginRun, PluginTasks};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Fields>>>);

impl Logs {
    fn find(&self, message: &str) -> Option<Fields> {
        let logs = self.0.lock().unwrap();
        logs.iter()
            .find(|fields| fields["message"] == message)
            .cloned()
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
        metadata.target() == "kxed::plugin"
    }

    fn event(&self, event: &Event<'_>) {
        let mut visitor = Visitor(Fields::new());
        visitor
            .0
            .insert("level".into(), event.metadata().level().to_string());
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

struct Exploding;

impl Plugin for Exploding {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.spawn("ticker", async {
            tokio::task::yield_now().await;
            panic!("ticker exploded");
        })
    }
}

/// 运行期 managed task 失败只会让 readiness 变红；日志必须当场说明是哪个 plugin 的哪个 task、为什么。
#[tokio::test]
async fn a_failed_managed_task_is_logged_with_its_plugin_task_and_panic_message() {
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    crate::testing::pin_callsite_interest();
    let mut manager = PluginManager::new();
    manager.register(Exploding).unwrap();
    manager.boot().await.unwrap();

    let deadline = tokio::time::Instant::now() + crate::testing::EVENT_LIMIT;
    let event = loop {
        if let Some(event) = logs.find("plugin managed task") {
            break event;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "no managed task failure was logged"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(event["level"], "ERROR");
    assert!(event["plugin"].ends_with("Exploding"), "{event:?}");
    assert_eq!(event["task"], "ticker");
    assert!(event["error"].starts_with("panicked"), "{event:?}");
    assert!(!event["error"].contains("ticker exploded"), "{event:?}");
    let error = manager.shutdown().await.unwrap_err().to_string();
    assert!(error.contains("panicked"), "{error}");
    assert!(!error.contains("ticker exploded"), "{error}");
}

struct Stuck;

impl Plugin for Stuck {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.spawn("stuck-poller", async {
            loop {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    }
}

#[tokio::test]
async fn a_shutdown_timeout_names_the_managed_tasks_that_were_still_running() {
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    crate::testing::pin_callsite_interest();
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_millis(100));
    manager.register(Stuck).unwrap();
    manager.boot().await.unwrap();

    manager.shutdown().await.unwrap_err();

    let event = logs
        .find("plugin managed tasks did not stop before the deadline and are aborted")
        .expect("the timeout names the unfinished tasks");
    assert_eq!(event["level"], "WARN");
    assert!(event["plugin"].ends_with("Stuck"), "{event:?}");
    assert_eq!(event["tasks"], r#"["stuck-poller"]"#);
}

struct Scope;

impl Plugin for Scope {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.provide(ctx.tasks()?)?;
        Ok(())
    }
}

async fn scoped_tasks() -> (PluginManager, Arc<PluginTasks>) {
    let mut manager = PluginManager::new();
    manager.register(Scope).unwrap();
    manager.boot().await.unwrap();
    let tasks = manager.app_state().require::<PluginTasks>().unwrap();
    (manager, tasks)
}

/// 进程级 blocking 队列由所有 plugin 共享；单个 plugin 的 1024 上限先触发，所以用两个 plugin 才能填满它。
#[tokio::test]
async fn a_full_process_blocking_queue_rejects_new_work_and_recovers_after_drain() {
    let _queue = super::BLOCKING_QUEUE.lock().await;
    let (_first_manager, first) = scoped_tasks().await;
    let (_second_manager, second) = scoped_tasks().await;
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let hold = |gate: Arc<(Mutex<bool>, Condvar)>| {
        move || {
            let (open, opened) = &*gate;
            let mut open = open.lock().unwrap();
            while !*open {
                open = opened.wait(open).unwrap();
            }
        }
    };
    let mut accepted = (0..MANAGED_TASK_CAPACITY)
        .map(|id| {
            first
                .spawn_blocking(format!("held-{id}"), hold(gate.clone()))
                .unwrap()
        })
        .collect::<Vec<_>>();

    let ran = Arc::new(AtomicBool::new(false));
    let rejection = (0..=32).find_map(|id| {
        let ran = ran.clone();
        match second.spawn_blocking(format!("overflow-{id}"), move || {
            ran.store(true, Ordering::Release)
        }) {
            Ok(task) => {
                accepted.push(task);
                None
            }
            Err(error) => Some(error),
        }
    });
    let rejection =
        rejection.expect("a full shared queue must reject within one worker pool of extra work");
    assert!(
        matches!(&rejection, PluginError::Capacity(message)
            if message.contains("blocking executor reached its 1024 queued task limit")),
        "{rejection}"
    );
    let rejected_ran = ran.load(Ordering::Acquire);

    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    for task in accepted {
        tokio::time::timeout(crate::testing::EVENT_LIMIT, task)
            .await
            .unwrap()
            .unwrap();
    }
    assert!(!rejected_ran);
    let recovered = second.spawn_blocking("after-drain", || 7).unwrap();
    assert_eq!(
        tokio::time::timeout(crate::testing::EVENT_LIMIT, recovered)
            .await
            .unwrap()
            .unwrap(),
        7
    );
}

/// 名字按字节计上限；拒绝发生在登记之前，被拒的 future 与闭包都不会运行，错误也不回显名字。
#[tokio::test]
async fn managed_task_names_accept_exactly_256_bytes_and_reject_longer() {
    let _queue = super::BLOCKING_QUEUE.lock().await;
    let (_manager, tasks) = scoped_tasks().await;
    let exact = "é".repeat(128);
    assert_eq!(exact.len(), 256);
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    tasks
        .spawn(exact.clone(), async move {
            let _ = done_tx.send(());
            Ok(())
        })
        .expect("a 256-byte name is admitted");
    tokio::time::timeout(crate::testing::EVENT_LIMIT, done_rx)
        .await
        .unwrap()
        .unwrap();
    let blocking = tasks
        .spawn_blocking(exact, || 1)
        .expect("a 256-byte blocking name is admitted");
    assert_eq!(
        tokio::time::timeout(crate::testing::EVENT_LIMIT, blocking)
            .await
            .unwrap()
            .unwrap(),
        1
    );

    let long = format!("secret-{}", "x".repeat(250));
    assert_eq!(long.len(), 257);
    let ran = Arc::new(AtomicBool::new(false));
    let async_ran = ran.clone();
    let error = tasks
        .spawn(long.clone(), async move {
            async_ran.store(true, Ordering::Release);
            Ok(())
        })
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("managed task name exceeds 256 bytes"),
        "{error}"
    );
    assert!(!error.contains("secret-"), "{error}");
    let blocking_ran = ran.clone();
    assert!(
        tasks
            .spawn_blocking(long, move || blocking_ran.store(true, Ordering::Release))
            .is_err()
    );
    tokio::task::yield_now().await;
    assert!(!ran.load(Ordering::Acquire));
}

/// paused time 下 sleep 只在运行时空闲后推进，窗口结束时 shutdown 已经停在等待被托管的 future 上。
#[tokio::test(start_paused = true)]
async fn a_detachable_dropped_midway_finishes_in_the_group_and_shutdown_waits_for_it() {
    let (mut manager, tasks) = scoped_tasks().await;
    let (open, gate) = tokio::sync::oneshot::channel::<()>();
    let finished = Arc::new(AtomicBool::new(false));
    let marker = finished.clone();
    let mut work = tasks
        .detachable("held", async move {
            let _ = gate.await;
            marker.store(true, Ordering::Release);
        })
        .unwrap();
    assert!(futures_util::poll!(&mut work).is_pending());
    drop(work);
    let shutdown = tokio::spawn(async move { manager.shutdown().await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!shutdown.is_finished());
    open.send(()).unwrap();
    tokio::time::timeout(crate::testing::EVENT_LIMIT, shutdown)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(finished.load(Ordering::Acquire));
}

#[tokio::test]
async fn finished_managed_work_returns_its_slot_without_a_later_admission() {
    let (_manager, tasks) = scoped_tasks().await;
    for id in 0..2 * MANAGED_TASK_CAPACITY {
        assert_eq!(
            tasks
                .detachable(format!("inline-{id}"), async move { id })
                .unwrap()
                .await,
            Ok(id)
        );
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        tasks
            .spawn(format!("spawned-{id}"), async move {
                let _ = done_tx.send(());
                Ok(())
            })
            .unwrap();
        done_rx.await.unwrap();
    }
}
