use super::*;
use crate::wire_shape::{WireShape, MAX_WIRE_SHAPES};

const HOST_ID: u64 = (1 << 56) | 7;

fn shape(id: u64, shape: u64) -> WireShape {
    WireShape { id, shape }
}

async fn shaped(shapes: Vec<WireShape>) -> FabricHandle {
    let config = FabricConfig::with_ephemeral_ports().expect("shape config");
    let shapes = WireShapes::new(shapes).expect("valid shape table");
    boot_inner_with_shapes(
        config,
        Arc::new(EchoHandler),
        false,
        Arc::new(|| true),
        shapes,
    )
    .await
    .expect("shaped fabric")
}

async fn ask(from: &FabricHandle, to: &FabricHandle, kind: u16) -> Result<Bytes, AskErr> {
    from.ask(
        Dest::Node(to.local_id()),
        kind,
        Bytes::from_static(b"shape"),
        Duration::from_secs(5),
    )
    .await
}

/// 两端对 kind 40 声明了不同形状：定向 ask 在发送前按 NoRoute 拒绝并计数，
/// 同一 session 上形状一致的 kind 41 与只有一端声明的 kind 42 照常应答。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kind_with_different_shapes_is_refused_and_the_rest_flows() {
    let left = shaped(vec![
        shape(40, 1),
        shape(41, 5),
        shape(42, 9),
        shape(HOST_ID, 1),
    ])
    .await;
    let right = shaped(vec![shape(40, 2), shape(41, 5), shape(HOST_ID, 2)]).await;
    connect_direct(&left, &right).await.unwrap();

    assert!(matches!(ask(&left, &right, 40).await, Err(AskErr::NoRoute)));
    let metrics = left.render_metrics();
    assert!(
        metrics.contains("kxed_fabric_wire_shape_mismatch_total 1\n"),
        "{metrics}"
    );
    assert!(
        metrics.contains("kxed_fabric_wire_shape_mismatch_peers 1\n"),
        "{metrics}"
    );
    assert_eq!(
        ask(&left, &right, 41).await.unwrap(),
        Bytes::from_static(b"shape")
    );
    assert_eq!(
        ask(&left, &right, 42).await.unwrap(),
        Bytes::from_static(b"shape")
    );
    assert!(matches!(ask(&right, &left, 40).await, Err(AskErr::NoRoute)));

    assert!(!left.peer_wire_shape_matches(right.local_id(), HOST_ID));
    assert!(left.peer_wire_shape_matches(right.local_id(), 42));
    assert!(
        left.peer_wire_shape_matches(NodeId(99), HOST_ID),
        "没有 session 的对端无从比对"
    );
    left.shutdown().await;
    right.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shapes_declared_on_one_end_only_never_refuse() {
    let left = shaped(vec![shape(40, 1), shape(HOST_ID, 1)]).await;
    let right = shaped(Vec::new()).await;
    connect_direct(&left, &right).await.unwrap();
    assert_eq!(
        ask(&left, &right, 40).await.unwrap(),
        Bytes::from_static(b"shape")
    );
    assert_eq!(
        ask(&right, &left, 40).await.unwrap(),
        Bytes::from_static(b"shape")
    );
    assert!(left.peer_wire_shape_matches(right.local_id(), HOST_ID));
    assert!(left
        .render_metrics()
        .contains("kxed_fabric_wire_shape_mismatch_peers 0\n"));
    left.shutdown().await;
    right.shutdown().await;
}

#[tokio::test]
async fn boot_refuses_an_oversized_or_duplicated_shape_table() {
    let boot = |shapes: Vec<WireShape>| async move {
        let config = FabricConfig::with_ephemeral_ports().expect("shape config");
        FabricHandle::boot_gated_with_wire_shapes(config, Arc::new(EchoHandler), || true, shapes)
            .await
    };
    let oversized = (0..=MAX_WIRE_SHAPES as u64)
        .map(|index| shape(100 + index, 0))
        .collect();
    let error = boot(oversized)
        .await
        .err()
        .expect("4097 entries must be refused");
    assert!(error.to_string().contains("at most 4096"), "{error}");
    let error = boot(vec![shape(40, 1), shape(40, 2)])
        .await
        .err()
        .expect("duplicates must be refused");
    assert!(error.to_string().contains("twice"), "{error}");
    let handle = boot(vec![shape(40, 1)]).await.expect("a valid table boots");
    handle.shutdown().await;
}
