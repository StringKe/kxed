use crate::support::{
    mesh_addr_of, mesh_config, mesh_url, start_node, start_peer, wait_for_peers, POLL_STEP,
    PSK_PRIMARY,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshDirection, MeshError, MeshPlugin};
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{CallFailure, FailureClass};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

const CANCEL_CALL_TIMEOUT: Duration = Duration::from_secs(5);
const SHORT_CALL_TIMEOUT: Duration = Duration::from_millis(100);
const SLOW_HANDLER_DELAY: Duration = Duration::from_secs(2);

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct InvoiceReq {
    order_id: String,
    cents: u64,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct InvoiceResp {
    invoice_no: String,
    handled_by: String,
    caller_slug: String,
    custom_tag: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct OrderEvent {
    order_id: String,
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn forward_and_reverse_rpc_share_single_connection_with_cancel_propagation() {
    let cancelled_flag = Arc::new(AtomicBool::new(false));
    let started_notify = Arc::new(Notify::new());
    let cancelled_clone = Arc::clone(&cancelled_flag);
    let started_clone = Arc::clone(&started_notify);

    let billing_plugin = MeshPlugin::new()
        .with_config(mesh_config(PSK_PRIMARY, &[], &[], "billing-1", vec![]))
        .with_call_handler("invoices.create", |caller, req: InvoiceReq| async move {
            Ok(InvoiceResp {
                invoice_no: format!("INV-{}", req.order_id),
                handled_by: "billing-1".to_owned(),
                caller_slug: caller.peer_slug.clone(),
                custom_tag: caller.meta.get("x-test-tag").cloned(),
            })
        })
        .with_call_handler("invoices.slow", |_caller, _req: InvoiceReq| async move {
            tokio::time::sleep(SLOW_HANDLER_DELAY).await;
            Ok(InvoiceResp {
                invoice_no: "LATE".to_owned(),
                handled_by: "billing-1".to_owned(),
                caller_slug: String::new(),
                custom_tag: None,
            })
        })
        .with_call_handler("invoices.cancellable", move |_caller, _req: InvoiceReq| {
            let cancelled = Arc::clone(&cancelled_clone);
            let started = Arc::clone(&started_clone);
            async move {
                struct DropFlag(Arc<AtomicBool>);
                impl Drop for DropFlag {
                    fn drop(&mut self) {
                        self.0.store(true, Ordering::SeqCst);
                    }
                }
                let _flag = DropFlag(cancelled);
                started.notify_one();
                tokio::time::sleep(SLOW_HANDLER_DELAY).await;
                Ok(InvoiceResp {
                    invoice_no: "LATE".to_owned(),
                    handled_by: "billing-1".to_owned(),
                    caller_slug: String::new(),
                    custom_tag: None,
                })
            }
        });
    let billing = start_node("billing", None, billing_plugin).await;
    let billing_mesh = mesh_addr_of(&billing);
    assert_ne!(
        billing.http_addr(),
        billing_mesh,
        "mesh listener must bind independently from HTTP"
    );

    let orders_plugin = MeshPlugin::new()
        .with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "orders-1",
            vec![("billing", vec![mesh_url(billing_mesh)])],
        ))
        .with_call_handler("orders.lookup", |caller, order_id: String| async move {
            Ok(format!("order:{order_id}:from:{}", caller.peer_slug))
        });
    let orders = start_peer("orders", orders_plugin).await;

    wait_for_peers(orders.app(), "billing", 1).await;
    wait_for_peers(billing.app(), "orders", 1).await;

    let billing_peers = billing.app().mesh().peers();
    assert_eq!(billing_peers.len(), 1);
    assert_eq!(billing_peers[0].slug, "orders");
    assert_eq!(billing_peers[0].direction, MeshDirection::Inbound);

    // 正向 RPC（orders -> billing）
    let resp: InvoiceResp = orders
        .app()
        .mesh()
        .peer("billing")
        .with_meta("x-test-tag", "mesh-e2e")
        .call::<InvoiceReq, InvoiceResp>(
            "invoices.create",
            &InvoiceReq {
                order_id: "o-100".to_owned(),
                cents: 4200,
            },
        )
        .await
        .expect("forward rpc");
    assert_eq!(resp.invoice_no, "INV-o-100");
    assert_eq!(resp.caller_slug, "orders");
    assert_eq!(resp.custom_tag.as_deref(), Some("mesh-e2e"));

    // 反向 RPC（billing -> orders），复用 orders 拨出的同一条长连接
    let reverse: String = billing
        .app()
        .mesh()
        .peer("orders")
        .call::<String, String>("orders.lookup", &"o-100".to_owned())
        .await
        .expect("reverse rpc over inbound connection");
    assert_eq!(reverse, "order:o-100:from:billing");

    // 未注册方法返回 Settled / MethodNotFound
    let missing = orders
        .app()
        .mesh()
        .peer("billing")
        .call::<String, String>("no.such.method", &"x".to_owned())
        .await
        .expect_err("missing method must fail");
    assert!(matches!(missing, MeshError::MethodNotFound { .. }));
    assert_eq!(missing.class(), FailureClass::Settled);

    // 超时返回 Indeterminate / Timeout
    let timed_out = orders
        .app()
        .mesh()
        .peer("billing")
        .timeout(SHORT_CALL_TIMEOUT)
        .call::<InvoiceReq, InvoiceResp>(
            "invoices.slow",
            &InvoiceReq {
                order_id: "o-slow".to_owned(),
                cents: 1,
            },
        )
        .await
        .expect_err("slow call must time out");
    assert!(
        matches!(timed_out, MeshError::Timeout { .. }),
        "expected MeshError::Timeout, got {timed_out:?}"
    );
    assert_eq!(timed_out.class(), FailureClass::Indeterminate);

    // 调用方 drop 自动发送 Cancel 帧取消远端执行
    cancelled_flag.store(false, Ordering::SeqCst);
    let peer = orders
        .app()
        .mesh()
        .peer("billing")
        .timeout(CANCEL_CALL_TIMEOUT);
    let req = InvoiceReq {
        order_id: "o-cancel".to_owned(),
        cents: 1,
    };
    let mut call_fut = Box::pin(peer.call::<InvoiceReq, InvoiceResp>("invoices.cancellable", &req));
    tokio::select! {
        _ = &mut call_fut => panic!("slow call finished unexpectedly"),
        () = started_notify.notified() => {}
    }
    drop(call_fut);

    let deadline = Instant::now() + EVENT_LIMIT;
    while !cancelled_flag.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < deadline,
            "remote handler was not cancelled"
        );
        tokio::time::sleep(POLL_STEP).await;
    }

    let _ = orders.shutdown().await;
    let _ = billing.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn notify_notify_ack_and_broadcast_all_reach_multiple_replicas() {
    let count_a = Arc::new(AtomicUsize::new(0));
    let count_b = Arc::new(AtomicUsize::new(0));
    let ack_count = Arc::new(AtomicUsize::new(0));

    let hub_plugin =
        MeshPlugin::new().with_config(mesh_config(PSK_PRIMARY, &[], &[], "gateway-1", vec![]));
    let gateway = start_node("gateway", None, hub_plugin).await;
    let gateway_mesh = mesh_addr_of(&gateway);

    let ca = Arc::clone(&count_a);
    let ac = Arc::clone(&ack_count);
    let worker_a_plugin = MeshPlugin::new()
        .with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "worker-a",
            vec![("gateway", vec![mesh_url(gateway_mesh)])],
        ))
        .with_notify_handler("cache.invalidate", move |_caller, _evt: OrderEvent| {
            let c = Arc::clone(&ca);
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        })
        .with_notify_handler("order.paid", move |_caller, _evt: OrderEvent| {
            let c = Arc::clone(&ac);
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        });
    let worker_a = start_peer("worker", worker_a_plugin).await;

    let cb = Arc::clone(&count_b);
    let worker_b_plugin = MeshPlugin::new()
        .with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "worker-b",
            vec![("gateway", vec![mesh_url(gateway_mesh)])],
        ))
        .with_notify_handler("cache.invalidate", move |_caller, _evt: OrderEvent| {
            let c = Arc::clone(&cb);
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        });
    let worker_b = start_peer("worker", worker_b_plugin).await;

    wait_for_peers(gateway.app(), "worker", 2).await;

    // 定向实例 notify_ack
    gateway
        .app()
        .mesh()
        .peer("worker")
        .instance("worker-a")
        .notify_ack(
            "order.paid",
            &OrderEvent {
                order_id: "p-1".to_owned(),
            },
        )
        .await
        .expect("notify_ack to worker-a");
    assert_eq!(ack_count.load(Ordering::SeqCst), 1);

    // 定向实例 fire-and-forget notify
    gateway
        .app()
        .mesh()
        .peer("worker")
        .instance("worker-a")
        .notify(
            "order.paid",
            &OrderEvent {
                order_id: "p-2".to_owned(),
            },
        )
        .await
        .expect("notify to worker-a");
    let deadline = Instant::now() + EVENT_LIMIT;
    while ack_count.load(Ordering::SeqCst) < 2 {
        assert!(Instant::now() < deadline, "notify not observed");
        tokio::time::sleep(POLL_STEP).await;
    }

    // broadcast_all 扇出到 worker 的全部 2 个在线实例
    let report = gateway
        .app()
        .mesh()
        .peer("worker")
        .broadcast_all(
            "cache.invalidate",
            &OrderEvent {
                order_id: "all-1".to_owned(),
            },
        )
        .await
        .expect("broadcast_all");
    assert_eq!(report.total, 2);
    assert_eq!(report.delivered, 2);
    assert!(report.is_all_delivered());
    assert_eq!(count_a.load(Ordering::SeqCst), 1);
    assert_eq!(count_b.load(Ordering::SeqCst), 1);

    let _ = worker_a.shutdown().await;
    let _ = worker_b.shutdown().await;
    let _ = gateway.shutdown().await;
}
