use super::PSK_PRIMARY;
use crate::mesh::AppCtxMesh;
use crate::mesh::config::{MeshConfig, MeshPeerConfig};
use crate::mesh::plugin::{MeshBoundAddr, MeshPlugin};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use kxed_core::{ProcessRole, SecretString};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

fn base_mesh_config(bind: Option<&str>) -> MeshConfig {
    MeshConfig {
        enabled: true,
        bind: bind.map(str::to_owned),
        psk: Some(SecretString::from(PSK_PRIMARY.to_owned())),
        reconnect_backoff: Duration::from_millis(50),
        ..MeshConfig::default()
    }
}

#[test]
fn effective_bind_for_role_skips_worker_by_default_and_honors_listen_in_worker() {
    let mut cfg = base_mesh_config(Some("10.61.0.124:28012"));
    let expected: SocketAddr = "10.61.0.124:28012".parse().unwrap();

    assert!(!cfg.listen_in_worker, "listen_in_worker defaults to false");
    assert_eq!(
        cfg.effective_bind_for_role(ProcessRole::All).unwrap(),
        Some(expected)
    );
    assert_eq!(
        cfg.effective_bind_for_role(ProcessRole::Web).unwrap(),
        Some(expected)
    );
    assert_eq!(
        cfg.effective_bind_for_role(ProcessRole::Worker).unwrap(),
        None
    );

    cfg.listen_in_worker = true;
    assert_eq!(
        cfg.effective_bind_for_role(ProcessRole::Worker).unwrap(),
        Some(expected)
    );
}

#[tokio::test]
async fn worker_role_skips_mesh_bind_and_keeps_outbound_peer_dialers_active() {
    // 1. 启动对端 hub 监听真实回环端口并注册 RPC 处理器。
    let hub_cfg = base_mesh_config(Some("127.0.0.1:0"));
    let mut hub = PluginHarness::new()
        .config_override("app.slug", "hub")
        .plugin(
            MeshPlugin::new()
                .with_config(hub_cfg)
                .with_call_handler("echo", |_caller, input: String| async move {
                    Ok(format!("hub:{input}"))
                }),
        )
        .boot()
        .await
        .expect("hub boots");
    let hub_addr = hub
        .state::<MeshBoundAddr>()
        .expect("hub binds mesh listener")
        .0;

    // 2. worker 共用包含冲突/不可绑定 mesh.bind 的配置（listen_in_worker = false）：
    //    既不尝试绑定已占用端口，也不尝试绑定本机不存在的私网 IP，但出站拨号器正常连通 hub。
    for shared_bind in [hub_addr.to_string(), "10.61.0.124:28012".to_owned()] {
        let mut peers = BTreeMap::new();
        peers.insert(
            "hub".to_owned(),
            MeshPeerConfig::new(vec![format!("ws://{hub_addr}/_mesh/v1")]),
        );
        let mut worker_cfg = base_mesh_config(Some(&shared_bind));
        worker_cfg.peers = peers;

        let mut worker = PluginHarness::new()
            .state(ProcessRole::Worker)
            .config_override("app.slug", "worker_node")
            .plugin(MeshPlugin::new().with_config(worker_cfg))
            .boot()
            .await
            .unwrap_or_else(|err| {
                panic!("worker must skip unbindable/conflicting mesh.bind `{shared_bind}`: {err}")
            });

        assert!(
            worker.state::<MeshBoundAddr>().is_none(),
            "worker with listen_in_worker=false must not publish MeshBoundAddr"
        );
        assert!(
            worker.app().mesh().bound_addr().is_none(),
            "worker with listen_in_worker=false must not bind listener"
        );

        let reply: String = tokio::time::timeout(EVENT_LIMIT, async {
            loop {
                match worker
                    .app()
                    .mesh()
                    .peer("hub")
                    .call::<_, String>("echo", &"from-worker".to_owned())
                    .await
                {
                    Ok(resp) => break resp,
                    Err(_) => tokio::time::sleep(Duration::from_millis(25)).await,
                }
            }
        })
        .await
        .expect("worker outbound peer dialer must reach hub");
        assert_eq!(reply, "hub:from-worker");
        worker.shutdown().await.unwrap();
    }

    hub.shutdown().await.unwrap();
}

#[tokio::test]
async fn worker_role_binds_mesh_listener_when_listen_in_worker_is_enabled() {
    let mut worker_cfg = base_mesh_config(Some("127.0.0.1:0"));
    worker_cfg.listen_in_worker = true;

    let mut worker = PluginHarness::new()
        .state(ProcessRole::Worker)
        .config_override("app.slug", "worker_listener")
        .plugin(
            MeshPlugin::new()
                .with_config(worker_cfg)
                .with_call_handler("worker.echo", |_caller, input: String| async move {
                    Ok(format!("worker:{input}"))
                }),
        )
        .boot()
        .await
        .expect("worker with listen_in_worker=true boots");

    let bound = worker
        .state::<MeshBoundAddr>()
        .expect("worker with listen_in_worker=true must bind listener")
        .0;
    assert_eq!(worker.app().mesh().bound_addr(), Some(bound));

    let mut peers = BTreeMap::new();
    peers.insert(
        "worker_listener".to_owned(),
        MeshPeerConfig::new(vec![format!("ws://{bound}/_mesh/v1")]),
    );
    let mut dialer_cfg = base_mesh_config(None);
    dialer_cfg.peers = peers;
    let mut dialer = PluginHarness::new()
        .config_override("app.slug", "caller_node")
        .plugin(MeshPlugin::new().with_config(dialer_cfg))
        .boot()
        .await
        .expect("dialer boots");

    let reply: String = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            match dialer
                .app()
                .mesh()
                .peer("worker_listener")
                .call::<_, String>("worker.echo", &"hello".to_owned())
                .await
            {
                Ok(resp) => break resp,
                Err(_) => tokio::time::sleep(Duration::from_millis(25)).await,
            }
        }
    })
    .await
    .expect("peer must reach worker listener when listen_in_worker=true");
    assert_eq!(reply, "worker:hello");

    dialer.shutdown().await.unwrap();
    worker.shutdown().await.unwrap();
}
