//! 多个 listener 一起启动时，绑定失败的错误要说明是哪个 listener、哪个地址。

use kxed::prelude::*;

#[tokio::test]
async fn a_bind_conflict_names_the_listener_and_its_address() {
    let occupied = std::net::UdpSocket::bind("127.0.0.1:0").expect("occupy a UDP port");
    let addr = occupied.local_addr().expect("occupied address");
    let error = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind(addr)
        .on_udp(|_datagram, _ctx| async { Ok(()) })
        .start()
        .await
        .err()
        .expect("a UDP address that is already bound must abort startup");
    let rendered = format!("{error:?}");
    assert!(rendered.contains("server.udp.bind"), "{rendered}");
    assert!(rendered.contains(&addr.to_string()), "{rendered}");
    assert!(!rendered.contains("server.tcp.bind"), "{rendered}");
}
