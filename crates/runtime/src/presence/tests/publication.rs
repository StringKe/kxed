use super::*;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

struct SinkState {
    presence: Arc<PresenceRuntime>,
    warned: AtomicBool,
    unbind_finished: AtomicBool,
}

/// 在 presence 的 warn 里同步等待另一线程完成一次 unbind，模拟阻塞的日志 sink：warn 若仍在 mutation 锁内写出，那次 unbind 要等 sink 返回才能拿到锁。
#[derive(Clone)]
struct BlockingSink(Arc<SinkState>);

impl Subscriber for BlockingSink {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_runtime::presence")
            && *metadata.level() == tracing::Level::WARN
    }

    fn event(&self, _event: &Event<'_>) {
        self.0.warned.store(true, Ordering::Release);
        let presence = self.0.presence.clone();
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let uid = Uid(Bytes::from_static(b"unrelated-user"));
            let _ = presence.unbind_user(&uid, ConnId(u64::MAX));
            let _ = done.send(());
        });
        let completed = finished.recv_timeout(EVENT_LIMIT).is_ok();
        self.0.unbind_finished.store(completed, Ordering::Release);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// 只数 presence 的 WARN 事件。
#[derive(Clone)]
struct WarnCounter(Arc<AtomicU64>);

impl Subscriber for WarnCounter {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_runtime::presence")
            && *metadata.level() == tracing::Level::WARN
    }

    fn event(&self, _event: &Event<'_>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// Fabric 不可用时每次变更都漏投：告警按窗口去重，漏投总数与恢复请求仍逐次精确计数。
#[tokio::test]
async fn repeated_missed_publications_warn_once_but_count_every_miss() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::managed(fabric.clone()).unwrap();
    let warns = WarnCounter(Arc::new(AtomicU64::new(0)));
    fabric.begin_shutdown();
    {
        let _guard = tracing::subscriber::set_default(warns.clone());
        kxed_core::testing::pin_callsite_interest();
        for index in 0..5_u8 {
            let uid = Uid(Bytes::from(vec![b'u', index]));
            let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
            assert_eq!(
                presence.bind_user(uid, presence.conns.alloc(), sender),
                Ok(())
            );
        }
    }

    assert_eq!(warns.0.load(Ordering::Relaxed), 1);
    let rendered = presence.render_metrics();
    assert!(rendered.contains("kxed_presence_delivery_miss_total 5\n"));
    assert!(rendered.contains("kxed_presence_resync_request_total 5\n"));
    fabric.shutdown().await;
}

#[tokio::test]
async fn a_blocking_log_sink_does_not_hold_the_presence_mutation_lock() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::managed(fabric.clone()).unwrap();
    let sink = BlockingSink(Arc::new(SinkState {
        presence: presence.clone(),
        warned: AtomicBool::new(false),
        unbind_finished: AtomicBool::new(false),
    }));
    // Fabric 已停止发送而 Presence 仍开放：本次 bind 的广播被拒，必须告警并请求恢复。
    fabric.begin_shutdown();
    let uid = Uid(Bytes::from_static(b"logged-user"));
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    let bound = {
        let _guard = tracing::subscriber::set_default(sink.clone());
        kxed_core::testing::pin_callsite_interest();
        presence.bind_user(uid, presence.conns.alloc(), sender)
    };

    assert_eq!(bound, Ok(()));
    assert!(
        sink.0.warned.load(Ordering::Acquire),
        "the rejected broadcast was not logged"
    );
    assert!(
        sink.0.unbind_finished.load(Ordering::Acquire),
        "the warn was written while the mutation lock was held"
    );
    let rendered = presence.render_metrics();
    assert!(rendered.contains("kxed_presence_resync_request_total 1\n"));
    fabric.shutdown().await;
}
