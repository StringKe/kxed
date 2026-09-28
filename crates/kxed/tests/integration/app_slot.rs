use kxed::plugin::{Plugin, PluginFuture, PluginStart};
use kxed::{App, ConfigLoader, RuntimeConfig};

struct RefuseStart;

impl Plugin for RefuseStart {
    fn start<'a>(&'a mut self, _ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async { Err("start refused".into()) })
    }
}

/// 探测一对空闲端口再释放：Fabric 的 cluster listener 是 TCP、gossip 是 UDP，
/// 用固定端口才能证明上一个 App 的 kernel 已经真正停机，端口不再被占用。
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

fn fixed_port_config(cluster: u16, gossip: u16) -> RuntimeConfig {
    let repository = ConfigLoader::testing()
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
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository).unwrap()
}

/// APP_SLOT 必须覆盖到 FabricKernel 真正停机之后：提前释放会让下一个 App 在旧进程的
/// cluster listener 与 gossip socket 还在关闭时抢到槽位，固定端口下随机 AddrInUse。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_on_fixed_fabric_ports_does_not_race_the_previous_kernel() {
    let (cluster, gossip) = free_ports();

    for _ in 0..3 {
        let running = App::new()
            .runtime_config(fixed_port_config(cluster, gossip))
            .start()
            .await
            .expect("an App must start once the previous kernel released its ports");
        running.shutdown().await.expect("shutdown");
    }
}

/// 启动回滚同样要先停 kernel 再放 APP_SLOT；反过来时下一个 App 的 Fabric bind 会撞上旧 listener。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_after_a_failed_start_on_fixed_fabric_ports_does_not_race_the_previous_kernel() {
    let (cluster, gossip) = free_ports();

    for _ in 0..3 {
        let error = App::new()
            .runtime_config(fixed_port_config(cluster, gossip))
            .plugin(RefuseStart)
            .start()
            .await
            .err()
            .expect("a refusing plugin must abort startup");
        assert!(error.to_string().contains("start refused"), "{error}");
    }
    let running = App::new()
        .runtime_config(fixed_port_config(cluster, gossip))
        .start()
        .await
        .expect("an App must start once the rolled back kernel released its ports");
    running.shutdown().await.expect("shutdown");
}
