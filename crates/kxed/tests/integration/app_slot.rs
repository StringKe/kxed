use kxed::config::ConfigLoader;
use kxed::plugin::{Plugin, PluginResult, PluginRun};
use kxed::App;

struct RefuseStart;

impl Plugin for RefuseStart {
    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        Err("start refused".into())
    }
}

/// 探测一对空闲端口再释放：Fabric 的 cluster listener 为 TCP、gossip 为 UDP，复用固定端口才能验证前一个 `App` 的 kernel 已彻底停机并释放底层端口。
fn free_ports() -> (u16, u16) {
    let cluster = std::net::TcpListener::bind("127.0.0.1:0").expect("cluster probe");
    let gossip = std::net::UdpSocket::bind("127.0.0.1:0").expect("gossip probe");
    let ports = (
        cluster.local_addr().expect("cluster addr").port(),
        gossip.local_addr().expect("gossip addr").port(),
    );
    drop(cluster);
    drop(gossip);
    ports
}

fn fixed_port_config(cluster: u16, gossip: u16) -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.cluster.bind", format!("127.0.0.1:{cluster}"))
        .unwrap()
        .with_override("fabric.gossip.bind", format!("127.0.0.1:{gossip}"))
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.tcp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.udp.bind", "127.0.0.1:0")
        .unwrap()
}

/// `APP_SLOT` 必须持有至 `FabricKernel` 彻底停机之后：提前释放会让后一个 `App` 在前任实例的 cluster listener 与 gossip socket 尚未关闭完成时抢占槽位，固定端口下触发 `AddrInUse`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_on_fixed_fabric_ports_does_not_race_the_previous_kernel() {
    let (cluster, gossip) = free_ports();

    for _ in 0..3 {
        let running = App::new()
            .config(fixed_port_config(cluster, gossip))
            .start()
            .await
            .expect("an App must start once the previous kernel released its ports");
        running.shutdown().await.expect("shutdown");
    }
}

/// 启动回滚同样须先停机释放 kernel 再归还 `APP_SLOT`，否则后一个 `App` 的 Fabric bind 会与尚未释放的监听端口冲突。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_after_a_failed_start_on_fixed_fabric_ports_does_not_race_the_previous_kernel() {
    let (cluster, gossip) = free_ports();

    for _ in 0..3 {
        let error = App::new()
            .config(fixed_port_config(cluster, gossip))
            .plugin(RefuseStart)
            .start()
            .await
            .err()
            .expect("a refusing plugin must abort startup");
        assert!(error.to_string().contains("start refused"), "{error}");
    }
    let running = App::new()
        .config(fixed_port_config(cluster, gossip))
        .start()
        .await
        .expect("an App must start once the rolled back kernel released its ports");
    running.shutdown().await.expect("shutdown");
}
