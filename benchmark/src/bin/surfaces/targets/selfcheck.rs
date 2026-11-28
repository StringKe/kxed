use super::ALL;
use crate::load::Outcome;

const CALLS: usize = 3;
/// 每个面开两条客户端：S27 的两类客户端按开出的先后交替，一条只会走到其中一类。
const CLIENTS: usize = 2;
/// 这些面的 `kxed` 模式连接外部服务（PostgreSQL、MySQL、Valkey、TiDB、Redis、搜索引擎），只在 bench 环境运行。
const NEEDS_SERVICES: &[&str] = &["S12", "S12b", "S18", "S23", "S26b"];

/// 每个模式起一次服务端、开一条客户端调用几次：驱动自带的结果校验在 gate 里失败，不必等到 perf-smoke 或 AWS。
async fn check(id: &str) {
    let surface = super::find(id).unwrap_or_else(|| panic!("{id} is not registered"));
    for mode in surface.modes {
        let target = (surface.setup)(mode.to_string())
            .await
            .unwrap_or_else(|error| panic!("{id} {mode} setup: {error}"));
        let mut accepted = 0;
        let mut clients = Vec::new();
        for _ in 0..CLIENTS {
            clients.push(
                (target.open)()
                    .await
                    .unwrap_or_else(|error| panic!("{id} {mode} open: {error}")),
            );
        }
        for client in &mut clients {
            for call in 1..=CALLS {
                match client.call().await {
                    Ok(Outcome::Accepted) => accepted += 1,
                    Ok(Outcome::Rejected) => {}
                    Err(error) => panic!("{id} {mode} call {call}: {error}"),
                }
            }
        }
        drop(clients);
        target
            .stop
            .await
            .unwrap_or_else(|error| panic!("{id} {mode} stop: {error}"));
        assert!(accepted > 0, "{id} {mode} rejected every call");
    }
}

/// 每个面一个用例，nextest 让每个用例独占进程，面之间不共享全局状态。
macro_rules! checked {
    ($($name:ident => $id:literal),* $(,)?) => {
        const CHECKED: &[&str] = &[$($id),*];
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $name() {
                check($id).await;
            }
        )*
    };
}

checked! {
    s1_fabric_local_ask => "S1",
    s2_fabric_session_ask => "S2",
    s3_http_get => "S3",
    s4_http_auth => "S4",
    s5_websocket_echo => "S5",
    s6_websocket_fanout => "S6",
    s7_tcp_echo => "S7",
    s8_udp_echo => "S8",
    s9_presence_push => "S9",
    s10_event_emit => "S10",
    s11_task_submit => "S11",
    s13_resident_call => "S13",
    s15_dispatch_call => "S15",
    s16_livecell_event => "S16",
    s17_cache => "S17",
    s19_seaorm_query => "S19",
    s24_fly_table => "S24",
    s25_http_post_json => "S25",
    s26_durable_event => "S26",
    s27_sqlite_shared => "S27",
    s28_ws_auth => "S28",
}

#[test]
fn every_surface_is_self_checked_or_needs_services() {
    for surface in ALL {
        let checked = CHECKED.contains(&surface.id);
        let external = NEEDS_SERVICES.contains(&surface.id);
        assert!(
            checked != external,
            "{} must be in exactly one of CHECKED and NEEDS_SERVICES",
            surface.id
        );
    }
    assert_eq!(CHECKED.len() + NEEDS_SERVICES.len(), ALL.len());
}
