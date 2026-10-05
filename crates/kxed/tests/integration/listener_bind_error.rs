//! 多个 listener 一起启动时，绑定失败的错误要说明是哪个 listener、哪个地址。

use kxed::prelude::*;

#[tokio::test]
async fn a_bind_conflict_names_the_listener_and_its_address() {
    let occupied = std::net::UdpSocket::bind("127.0.0.1:0").expect("occupy a UDP port");
    let addr = occupied.local_addr().expect("occupied address");
    let repository = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| {
            loader.with_override("server.udp.listeners.voice.bind", addr.to_string())
        })
        .expect("overrides")
        .load()
        .expect("config");
    let error = App::new()
        .runtime_config(RuntimeConfig::from_repository(repository).expect("runtime config"))
        .tcp("game", TcpService::new(|_socket: Tcp| async { Ok(()) }))
        .udp("voice", UdpService::new(|_packet: Udp| async { Ok(()) }))
        .start()
        .await
        .err()
        .expect("a UDP address that is already bound must abort startup");
    let rendered = format!("{error:?}");
    assert!(
        rendered.contains("server.udp.listeners.voice.bind"),
        "{rendered}"
    );
    assert!(rendered.contains(&addr.to_string()), "{rendered}");
    assert!(!rendered.contains("server.tcp"), "{rendered}");
}

#[tokio::test]
async fn a_configured_listener_without_a_registration_fails_before_binding() {
    let repository = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.listeners.gmae.bind", "127.0.0.1:0"))
        .expect("overrides")
        .load()
        .expect("config");
    let error = App::new()
        .runtime_config(RuntimeConfig::from_repository(repository).expect("runtime config"))
        .tcp("game", TcpService::new(|_socket: Tcp| async { Ok(()) }))
        .start()
        .await
        .err()
        .expect("a configured name without App::tcp must abort startup");
    let rendered = error.to_string();
    assert!(
        rendered.contains("server.tcp.listeners.gmae is configured but no App::tcp(\"gmae\")"),
        "{rendered}"
    );
}
