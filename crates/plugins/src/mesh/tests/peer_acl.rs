use crate::mesh::error::MeshError;
use crate::mesh::test_mesh_loopback_pair;
use kxed_core::{CallFailure, FailureClass};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

#[tokio::test]
async fn allowed_peer_succeeds_for_call_notify_and_stream() {
    let ((caller, _), (_server_client, registrar)) =
        test_mesh_loopback_pair("gw_igaming", "gw_hub");
    let notify_done = Arc::new(Notify::new());
    let notify_done_cb = Arc::clone(&notify_done);

    registrar.register_call_with_peers("acl.echo", ["gw_igaming"], |_c, req: String| async move {
        Ok(format!("ok:{req}"))
    });
    registrar.register_notify_with_peers(
        "acl.ping",
        ["gw_igaming"],
        move |_c, _req: String| {
            let notify_done = Arc::clone(&notify_done_cb);
            async move {
                notify_done.notify_one();
                Ok(())
            }
        },
    );
    registrar.register_stream_with_peers(
        "acl.stream",
        ["gw_igaming"],
        |_c, _req: (), mut stream| async move {
            if let Ok(Some(chunk)) = stream.recv::<Vec<u8>>().await {
                let _ = stream.send(&chunk).await;
            }
            let _ = stream.close();
            Ok(())
        },
    );

    let reply: String = caller
        .peer("gw_hub")
        .call("acl.echo", &"hello".to_owned())
        .await
        .expect("allowed peer call must succeed");
    assert_eq!(reply, "ok:hello");

    caller
        .peer("gw_hub")
        .notify_ack("acl.ping", &"hi".to_owned())
        .await
        .expect("allowed peer notify ack must succeed");
    notify_done.notified().await;

    let mut stream = caller
        .peer("gw_hub")
        .open_stream("acl.stream", &())
        .await
        .expect("allowed peer stream must open");
    stream.send(&b"abc".to_vec()).await.expect("send chunk");
    assert_eq!(
        stream.recv::<Vec<u8>>().await.expect("recv chunk"),
        Some(b"abc".to_vec())
    );
}

#[tokio::test]
async fn disallowed_peer_fails_closed_before_handler_for_call_notify_and_stream() {
    let ((rogue, _), (_server_client, registrar)) =
        test_mesh_loopback_pair("rogue_spoke", "gw_hub");
    let call_hits = Arc::new(AtomicUsize::new(0));
    let notify_hits = Arc::new(AtomicUsize::new(0));
    let stream_hits = Arc::new(AtomicUsize::new(0));

    let call_hits_cb = Arc::clone(&call_hits);
    registrar.register_call_with_peers("acl.secret", ["gw_hub"], move |_c, req: String| {
        let hits = Arc::clone(&call_hits_cb);
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            Ok(req)
        }
    });
    let notify_hits_cb = Arc::clone(&notify_hits);
    registrar.register_notify_with_peers("acl.push", ["gw_hub"], move |_c, _req: String| {
        let hits = Arc::clone(&notify_hits_cb);
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    });
    let stream_hits_cb = Arc::clone(&stream_hits);
    registrar.register_stream_with_peers("acl.bulk", ["gw_hub"], move |_c, _req: (), _stream| {
        let hits = Arc::clone(&stream_hits_cb);
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    });

    let call_err: MeshError = rogue
        .peer("gw_hub")
        .call::<_, String>("acl.secret", &"x".to_owned())
        .await
        .expect_err("disallowed peer call must fail closed");
    assert!(matches!(call_err, MeshError::PeerNotAllowed { .. }));
    assert_eq!(CallFailure::class(&call_err), FailureClass::NotExecuted);
    assert_eq!(call_hits.load(Ordering::SeqCst), 0);

    let notify_err = rogue
        .peer("gw_hub")
        .notify_ack("acl.push", &"x".to_owned())
        .await
        .expect_err("disallowed peer notify ack must fail closed");
    assert!(matches!(notify_err, MeshError::PeerNotAllowed { .. }));
    assert_eq!(CallFailure::class(&notify_err), FailureClass::NotExecuted);
    assert_eq!(notify_hits.load(Ordering::SeqCst), 0);

    let mut stream = rogue
        .peer("gw_hub")
        .open_stream("acl.bulk", &())
        .await
        .expect("stream frame dispatched");
    let recv_res = stream.recv::<Vec<u8>>().await;
    assert!(
        matches!(recv_res, Err(_) | Ok(None)),
        "disallowed peer stream must be reset immediately, got {recv_res:?}"
    );
    assert_eq!(stream_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn empty_allowlist_and_repeated_rules_fail_closed_and_intersect() {
    let ((spoke_a, _), (_, registrar)) = test_mesh_loopback_pair("spoke_a", "gw_hub");
    let hits = Arc::new(AtomicUsize::new(0));

    let hits_empty = Arc::clone(&hits);
    registrar.register_call_with_peers(
        "acl.closed",
        Vec::<String>::new(),
        move |_c, req: String| {
            let hits = Arc::clone(&hits_empty);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                Ok(req)
            }
        },
    );

    // m1 允许 spoke_a + spoke_b；二次配置收敛为仅 spoke_b -> 交集不包含 spoke_a
    registrar.register_call("acl.intersect", |_c, req: String| async move { Ok(req) });
    registrar.set_allowed_peers("acl.intersect", ["spoke_a", "spoke_b"]);
    registrar.set_allowed_peers("acl.intersect", ["spoke_b"]);

    // 另一方法独立允许 spoke_a
    registrar.register_call_with_peers("acl.open_to_a", ["spoke_a"], |_c, req: String| async move {
        Ok(req)
    });

    let closed_err = spoke_a
        .peer("gw_hub")
        .call::<_, String>("acl.closed", &"payload".to_owned())
        .await
        .expect_err("empty allowlist must fail closed");
    assert!(matches!(closed_err, MeshError::PeerNotAllowed { .. }));
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let intersect_err = spoke_a
        .peer("gw_hub")
        .call::<_, String>("acl.intersect", &"payload".to_owned())
        .await
        .expect_err("intersection excluding spoke_a must fail closed");
    assert!(matches!(intersect_err, MeshError::PeerNotAllowed { .. }));

    let ok: String = spoke_a
        .peer("gw_hub")
        .call("acl.open_to_a", &"payload".to_owned())
        .await
        .expect("independent method allowing spoke_a must succeed");
    assert_eq!(ok, "payload");
}
