use super::*;
use crate::fabric::metrics::InboundDrop;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct PanicOnBoom(AtomicUsize);

impl MailboxHandler for PanicOnBoom {
    fn on_tell(&self, env: Envelope) {
        if &env.payload[..] == b"boom" {
            panic!("intentional tell route panic");
        }
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    fn on_ask(
        &self,
        env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        Box::pin(async move { Ok(env.payload) })
    }
}

async fn wait_delivered(handler: &PanicOnBoom) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while handler.0.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the Tell after a panicking route was not delivered");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panicking_tell_route_drops_one_frame_on_local_and_remote_paths() {
    let local_handler = Arc::new(PanicOnBoom::default());
    let local = FabricHandle::local_only(local_handler.clone()).await;
    assert_eq!(
        local.tell(Dest::Local, 40, Bytes::from_static(b"boom")),
        Ok(())
    );
    assert_eq!(
        local.tell(Dest::Local, 40, Bytes::from_static(b"next")),
        Ok(())
    );
    wait_delivered(&local_handler).await;
    assert_eq!(local.metrics().inbound_drop_count(InboundDrop::Panic), 1);
    assert_eq!(local.metrics().inbound_drop_total(), 1);
    assert!(
        local.task_failures().is_empty(),
        "{:?}",
        local.task_failures()
    );
    local.shutdown().await;

    let remote_handler = Arc::new(PanicOnBoom::default());
    let (a, b) = tcp_pair(Arc::new(EchoHandler), remote_handler.clone())
        .await
        .unwrap();
    let target = Dest::Node(b.local_id());
    assert_eq!(
        a.tell(target.clone(), 40, Bytes::from_static(b"boom")),
        Ok(())
    );
    assert_eq!(a.tell(target, 40, Bytes::from_static(b"next")), Ok(()));
    wait_delivered(&remote_handler).await;
    assert_eq!(b.metrics().inbound_drop_count(InboundDrop::Panic), 1);
    assert_eq!(b.metrics().inbound_drop_total(), 1);
    assert_eq!(
        a.session_count(),
        1,
        "a Tell panic must not close the session"
    );
    a.shutdown().await;
    b.shutdown().await;
}

struct RejectByPayload;

impl MailboxHandler for RejectByPayload {
    fn on_tell(&self, _env: Envelope) {}

    fn route_tell(&self, env: Envelope) -> Result<(), Reject> {
        match &env.payload[..] {
            b"busy" => Err(Reject::Busy),
            b"no_route" => Err(Reject::NoRoute),
            b"closed" => Err(Reject::Closed),
            _ => Ok(()),
        }
    }

    fn on_ask(
        &self,
        env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        Box::pin(async move { Ok(env.payload) })
    }
}

/// handler 拒绝按原因分开计数：Busy 与 NoRoute 是容量与路由的常态，其余才是 handler 自己的拒绝。
#[tokio::test]
async fn tell_route_rejections_are_counted_by_reason() {
    let handle = FabricHandle::local_only(Arc::new(RejectByPayload)).await;
    for payload in [
        &b"busy"[..],
        b"busy",
        b"no_route",
        b"closed",
        b"closed",
        b"closed",
        b"fine",
    ] {
        assert_eq!(
            handle.tell(Dest::Local, 40, Bytes::copy_from_slice(payload)),
            Ok(())
        );
    }
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while handle.metrics().inbound_drop_total() < 6 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("every rejected Tell is counted");
    let metrics = handle.metrics();
    assert_eq!(metrics.inbound_drop_count(InboundDrop::Busy), 2);
    assert_eq!(metrics.inbound_drop_count(InboundDrop::NoRoute), 1);
    assert_eq!(metrics.inbound_drop_count(InboundDrop::Rejected), 3);
    assert_eq!(metrics.inbound_drop_count(InboundDrop::Panic), 0);
    handle.shutdown().await;
}
