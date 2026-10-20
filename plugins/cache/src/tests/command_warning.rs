//! 启动档命令进程里进程内后端的锁不跨命令互斥：第一次取锁写一条 warn，指向 `cache.backend = "redis"`。

use super::*;
use kxed_core::command::CommandProcess;
use kxed_core::testing::UNTESTED_LEASE as HELD;
use std::sync::atomic::{AtomicUsize, Ordering};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// 只数文本含给定片段的 warn；`set_default` 只作用于当前线程，测试用单线程 runtime。
pub(super) struct Warnings(pub(super) &'static str, pub(super) Arc<AtomicUsize>);

impl Subscriber for Warnings {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut message = Message::default();
        event.record(&mut message);
        if *event.metadata().level() == Level::WARN && message.0.contains(self.0) {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[derive(Default)]
struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

async fn warnings_after_two_locks(command_process: bool) -> usize {
    let count = Arc::new(AtomicUsize::new(0));
    let _subscriber = tracing::subscriber::set_default(Warnings("cache.backend", count.clone()));
    let mut manager = manager();
    if command_process {
        manager.provide_framework_state(CommandProcess).unwrap();
    }
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let cache = manager.app_state().require::<Cache>().unwrap();
    for key in ["first", "second"] {
        let lock = cache.try_lock(key, HELD).await.unwrap().expect("free");
        assert!(lock.release().await.unwrap());
    }
    manager.shutdown().await.unwrap();
    count.load(Ordering::SeqCst)
}

#[tokio::test]
async fn a_command_process_warns_once_that_memory_locks_do_not_span_commands() {
    assert_eq!(warnings_after_two_locks(true).await, 1);
}

#[tokio::test]
async fn a_server_process_does_not_warn_about_memory_locks() {
    assert_eq!(warnings_after_two_locks(false).await, 0);
}
