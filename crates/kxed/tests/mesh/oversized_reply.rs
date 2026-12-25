use crate::support::{
    PSK_PRIMARY, mesh_addr_of, mesh_config, mesh_url, start_node, start_peer, wait_for_peers,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshError, MeshPlugin};
use kxed_core::testing::EVENT_LIMIT;
use std::time::Instant;

// 高度可压缩，压缩后远小于 64 KiB，但原始帧超过默认 max_frame_bytes。
const COMPRESSIBLE_REPLY_BYTES: usize = 200 * 1024;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn oversized_compressible_reply_fails_the_call_without_dropping_the_session() {
    let server_plugin = MeshPlugin::new()
        .with_config(mesh_config(PSK_PRIMARY, &[], &[], "reply-srv-1", vec![]))
        .with_call_handler("blob.big", |_caller, _req: ()| async move {
            Ok(vec![0u8; COMPRESSIBLE_REPLY_BYTES])
        })
        .with_call_handler("blob.small", |_caller, _req: ()| async move {
            Ok("ok".to_owned())
        });
    let server = start_node("reply_srv", None, server_plugin).await;

    let client_cfg = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "reply-cli-1",
        vec![("reply_srv", vec![mesh_url(mesh_addr_of(&server))])],
    );
    let client = start_peer("reply_cli", MeshPlugin::new().with_config(client_cfg)).await;
    wait_for_peers(client.app(), "reply_srv", 1).await;

    let peer = client.app().mesh().peer("reply_srv").timeout(EVENT_LIMIT);
    let started = Instant::now();
    let err = peer
        .call::<(), Vec<u8>>("blob.big", &())
        .await
        .expect_err("oversized reply must fail");
    assert!(
        started.elapsed() < EVENT_LIMIT,
        "error must arrive before the call deadline: {err:?}"
    );
    match err {
        MeshError::Remote { code, status, .. } => {
            assert_eq!(code, "mesh_reply_too_large");
            assert_eq!(status, 413);
        }
        other => panic!("expected Remote mesh_reply_too_large, got {other:?}"),
    }

    // 同一条连接上的后续小调用必须立即成功，证明会话没有被拆掉。
    let small: String = peer
        .call::<(), String>("blob.small", &())
        .await
        .expect("session must survive the oversized reply");
    assert_eq!(small, "ok");

    let _ = client.shutdown().await;
    let _ = server.shutdown().await;
}
