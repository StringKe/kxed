use crate::support::{
    mesh_addr_of, mesh_config, mesh_url, start_node, start_peer, wait_for_peers, POLL_STEP,
    PSK_PREVIOUS, PSK_PRIMARY, PSK_WRONG, REJECT_OBSERVE_WINDOW,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshPlugin};
use kxed_core::testing::EVENT_LIMIT;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

const STREAM_CREDITS: u32 = 2;
const STREAM_ITEM_COUNT: usize = 8;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn bidirectional_stream_with_credit_backpressure_and_cancel() {
    let stream_cancelled = Arc::new(AtomicBool::new(false));
    let cancel_flag = Arc::clone(&stream_cancelled);

    let mut srv_cfg = mesh_config(PSK_PRIMARY, &[], &[], "stream-srv-1", vec![]);
    srv_cfg.stream_initial_credits = STREAM_CREDITS;

    let server_plugin = MeshPlugin::new()
        .with_config(srv_cfg)
        .with_stream_handler(
            "events.echo",
            |_caller, prefix: String, mut stream| async move {
                while let Some(item) = stream.recv::<String>().await.map_err(kxed::AppErr::from)? {
                    stream
                        .send(&format!("{prefix}:{item}"))
                        .await
                        .map_err(kxed::AppErr::from)?;
                }
                stream.close().map_err(kxed::AppErr::from)?;
                Ok(())
            },
        )
        .with_stream_handler("events.hold", move |_caller, _req: String, mut stream| {
            let flag = Arc::clone(&cancel_flag);
            async move {
                let res = stream.recv::<String>().await;
                if res.is_err() || res.ok().flatten().is_none() {
                    flag.store(true, Ordering::SeqCst);
                }
                Ok(())
            }
        });
    let server = start_node("stream_srv", None, server_plugin).await;

    let mut cli_cfg = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "stream-cli-1",
        vec![("stream_srv", vec![mesh_url(mesh_addr_of(&server))])],
    );
    cli_cfg.stream_initial_credits = STREAM_CREDITS;
    let client = start_peer("stream_cli", MeshPlugin::new().with_config(cli_cfg)).await;

    wait_for_peers(client.app(), "stream_srv", 1).await;

    // 双向多帧互推：发送 8 帧超过初始信用 2，验证 StreamCredit 持续补充与收发无死锁
    let stream = client
        .app()
        .mesh()
        .peer("stream_srv")
        .open_stream("events.echo", &"ok".to_owned())
        .await
        .expect("open echo stream");
    let (sender, mut receiver) = stream.split();

    let send_task = tokio::spawn(async move {
        for i in 0..STREAM_ITEM_COUNT {
            sender.send(&format!("msg-{i}")).await.expect("send item");
        }
        sender.close().expect("close sender");
    });

    let mut received = Vec::new();
    while let Some(item) = receiver.recv::<String>().await.expect("recv item") {
        received.push(item);
    }
    send_task.await.expect("send task");

    assert_eq!(received.len(), STREAM_ITEM_COUNT);
    for (i, item) in received.iter().enumerate() {
        assert_eq!(item, &format!("ok:msg-{i}"));
    }

    // 丢弃流句柄触发 Cancel 帧，验证远端流处理器收到取消信号退出
    let hold_stream = client
        .app()
        .mesh()
        .peer("stream_srv")
        .open_stream("events.hold", &"go".to_owned())
        .await
        .expect("open hold stream");
    drop(hold_stream);

    let deadline = Instant::now() + EVENT_LIMIT;
    while !stream_cancelled.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < deadline,
            "stream cancel was not propagated"
        );
        tokio::time::sleep(POLL_STEP).await;
    }

    let _ = client.shutdown().await;
    let _ = server.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn auth_rejects_wrong_psk_and_unlisted_peer_but_accepts_previous_psk() {
    let hub_plugin = MeshPlugin::new()
        .with_config(mesh_config(
            PSK_PRIMARY,
            &[PSK_PREVIOUS],
            &["allowed_svc"],
            "hub-1",
            vec![],
        ))
        .with_call_handler("ping", |_caller, msg: String| async move {
            Ok(format!("pong:{msg}"))
        });
    let hub = start_node("hub", None, hub_plugin).await;
    let hub_url = mesh_url(mesh_addr_of(&hub));

    // 错误 PSK 被拒
    let bad_psk_client = start_peer(
        "allowed_svc",
        MeshPlugin::new().with_config(mesh_config(
            PSK_WRONG,
            &[],
            &[],
            "bad-psk-1",
            vec![("hub", vec![hub_url.clone()])],
        )),
    )
    .await;

    // 不在 allow_peers 白名单中的服务被拒
    let unlisted_client = start_peer(
        "intruder_svc",
        MeshPlugin::new().with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "intruder-1",
            vec![("hub", vec![hub_url.clone()])],
        )),
    )
    .await;

    // 使用 previous_psks 中的旧密钥平滑轮转接入成功
    let rotating_client = start_peer(
        "allowed_svc",
        MeshPlugin::new().with_config(mesh_config(
            PSK_PREVIOUS,
            &[PSK_PRIMARY],
            &[],
            "rot-1",
            vec![("hub", vec![hub_url])],
        )),
    )
    .await;

    wait_for_peers(rotating_client.app(), "hub", 1).await;
    tokio::time::sleep(REJECT_OBSERVE_WINDOW).await;

    assert!(bad_psk_client.app().mesh().peers().is_empty());
    let settle_deadline = Instant::now() + EVENT_LIMIT;
    while !unlisted_client.app().mesh().peers().is_empty() && Instant::now() < settle_deadline {
        tokio::time::sleep(POLL_STEP).await;
    }
    assert!(unlisted_client.app().mesh().peers().is_empty());
    assert_eq!(hub.app().mesh().peers().len(), 1);
    assert_eq!(hub.app().mesh().peers()[0].instance_id, "rot-1");

    let reply: String = rotating_client
        .app()
        .mesh()
        .peer("hub")
        .call::<String, String>("ping", &"rotated".to_owned())
        .await
        .expect("call with rotated psk");
    assert_eq!(reply, "pong:rotated");

    let _ = rotating_client.shutdown().await;
    let _ = unlisted_client.shutdown().await;
    let _ = bad_psk_client.shutdown().await;
    let _ = hub.shutdown().await;
}
