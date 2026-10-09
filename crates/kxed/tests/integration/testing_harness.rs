use kxed::app::AppCtxAccess as _;
use kxed::plugin::{Plugin, PluginBuild, PluginResult};
use kxed::testing::PluginHarness;

struct FacadeProbe;

impl Plugin for FacadeProbe {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.provide(47_usize)?;
        Ok(())
    }
}

#[tokio::test]
async fn facade_exposes_the_plugin_harness() {
    let mut running = PluginHarness::new()
        .plugin(FacadeProbe)
        .boot()
        .await
        .unwrap();
    assert_eq!(*running.require_state::<usize>().unwrap(), 47);
    running.shutdown().await.unwrap();
}

struct Greeting(&'static str);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_app_serves_provided_state_on_ephemeral_ports() {
    let app = kxed::App::new()
        .provide(Greeting("hello from state"))
        .routes(|router| {
            router.get("/greeting", |ctx: kxed::AppCtx| async move {
                ctx.state::<Greeting>()
                    .map_or("missing", |greeting| greeting.0)
            });
        });
    let running = kxed::testing::TestApp::start(app).await.unwrap();
    assert!(running.http_addr().ip().is_loopback());
    let response = crate::transport_limits::http_get(running.http, "/greeting", "").await;
    assert_eq!(running.state::<Greeting>().unwrap().0, "hello from state");
    running.shutdown().await.unwrap();
    assert!(response.ends_with("hello from state"), "{response}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_app_drives_http_websocket_and_tcp_clients() {
    use kxed::net::{Tcp, TcpService, Udp, UdpService};
    use kxed::prelude::*;

    let app = kxed::App::new()
        .routes(|router| {
            router.get("/ping", || async { "pong" });
            router.post(
                "/echo",
                |Json(body): Json<kxed::serde_json::Value>| async move { Json(body) },
            );
        })
        .ws("/ws", |mut socket: Ws| async move {
            while let Some(frame) = socket.recv().await? {
                if let WsFrame::Text(text) = frame {
                    socket.send_text(text)?;
                }
            }
            Ok(())
        })
        .tcp(
            "echo",
            TcpService::new(|mut tcp: Tcp| async move {
                while let Some(frame) = tcp.recv().await? {
                    tcp.send_bytes(frame)?;
                }
                Ok(())
            }),
        )
        .udp(
            "echo",
            UdpService::new(|packet: Udp| async move {
                packet.reply_bytes(packet.bytes().clone())?;
                Ok(())
            }),
        );
    let running = kxed::testing::TestApp::start(app).await.unwrap();
    let pong = running.get("/ping").send().await.unwrap();
    let pong = (pong.status(), pong.text().await.unwrap());
    let echoed: kxed::serde_json::Value = running
        .post("/echo")
        .json(&kxed::serde_json::json!({ "n": 7 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut socket = running.ws("/ws").await.unwrap();
    socket.send_text("hello").await.unwrap();
    let reply = socket.recv_text().await.unwrap();
    socket.close().await.unwrap();
    let rejected = running.ws("/missing").await.err().unwrap();
    let mut tcp = running.tcp("echo").await.unwrap();
    tcp.send(b"abc").await.unwrap();
    let frame = tcp.recv().await.unwrap();
    let udp = running.udp("echo").await.unwrap();
    udp.send(b"ping").await.unwrap();
    let datagram = udp.recv().await.unwrap();
    let missing = running.tcp("missing").await.err().unwrap();
    running.shutdown().await.unwrap();
    assert_eq!(missing.kind(), std::io::ErrorKind::NotConnected);
    assert_eq!(datagram.as_ref(), b"ping");
    assert_eq!(pong.0, 200);
    assert_eq!(pong.1, "pong");
    assert_eq!(echoed["n"], 7);
    assert_eq!(reply, "hello");
    assert_eq!(
        rejected.status().map(|status| status.as_u16()),
        Some(404),
        "{rejected}"
    );
    assert_eq!(frame.as_deref(), Some(b"abc".as_slice()));
}

#[tokio::test]
async fn providing_the_same_type_twice_fails_startup() {
    let app = kxed::App::new()
        .provide(Greeting("first"))
        .provide(Greeting("second"));
    assert!(kxed::testing::TestApp::start(app).await.is_err());
}
