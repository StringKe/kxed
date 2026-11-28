//! 多个 listener 一起启动时，绑定失败的错误要说明是哪个 listener、哪个地址。
//! 独立成单独的测试 target，避免其他集成测试模块链接进来的 `#[query]` 让空 `App` 自动挂载 `/_rpc/ws`。

use kxed::net::{Tcp, TcpService, Udp, UdpService, Ws, WsRoutes};
use kxed::prelude::*;

#[tokio::test]
async fn a_bind_conflict_names_the_listener_and_its_address() {
    let occupied = std::net::UdpSocket::bind("127.0.0.1:0").expect("occupy a UDP port");
    let addr = occupied.local_addr().expect("occupied address");
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| {
            loader.with_override("server.udp.listeners.voice.bind", addr.to_string())
        })
        .expect("overrides");
    let error = App::new()
        .config(loader)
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
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.listeners.gmae.bind", "127.0.0.1:0"))
        .expect("overrides");
    let error = App::new()
        .config(loader)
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

fn listener_config(overrides: &[(&str, String)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .expect("overrides");
    for (path, value) in overrides {
        loader = loader.with_override(path, value).expect("override");
    }
    loader
}

fn error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut rendered = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        rendered.push_str(": ");
        rendered.push_str(&cause.to_string());
        source = cause.source();
    }
    rendered
}

/// 一个端口由系统分配后立即释放；撞车判定在任何 bind 之前返回，这个端口不会真的被绑定。
fn released_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("pick a port");
    listener.local_addr().expect("picked address").port()
}

/// 同一份配置交给 `check_config` 与 `start`：两边要么都放行，要么都以同一句撞车原因拒绝。
async fn check_and_start(app: impl Fn() -> App, conflict: Option<&[String]>) {
    let report = app().check_config();
    let started = app().start().await;
    match conflict {
        None => {
            assert!(report.is_ok(), "{report}");
            started
                .expect("distinct listeners start")
                .shutdown()
                .await
                .expect("shutdown");
        }
        Some(expected) => {
            let checked = report.to_string();
            let error = started
                .err()
                .expect("the conflicting listeners must abort startup");
            let rendered = error_chain(&*error);
            assert!(!report.is_ok(), "{checked}");
            // 预检判 78 的撞车在启动时也是配置错误，不报成端口绑定失败。
            let category = error.downcast_ref::<kxed::plugin::PluginError>();
            assert!(
                category.is_some_and(kxed::plugin::PluginError::is_configuration),
                "{rendered}"
            );
            for fragment in expected {
                assert!(
                    checked.contains(fragment.as_str()),
                    "config check: {fragment:?} missing from {checked}"
                );
                assert!(
                    rendered.contains(fragment.as_str()),
                    "start: {fragment:?} missing from {rendered}"
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_config_check_and_start_reject_the_same_duplicate_listeners() {
    let port = released_port();
    let shared = format!("127.0.0.1:{port}");
    let clash =
        |earlier: &str, later: &str| vec![format!("{earlier} and {later} both bind TCP {shared}")];

    let management = [
        ("server.http.bind", shared.clone()),
        ("server.management.bind", shared.clone()),
    ];
    let app = || App::new().config(listener_config(&management));
    check_and_start(
        app,
        Some(clash("server.http.bind", "server.management.bind").as_slice()),
    )
    .await;

    let websocket = [
        ("server.http.bind", shared.clone()),
        ("server.websocket.bind", shared.clone()),
    ];
    let app = || {
        App::new()
            .config(listener_config(&websocket))
            .ws("/socket", |_socket: Ws| async move { Ok::<(), AppErr>(()) })
    };
    check_and_start(
        app,
        Some(clash("server.http.bind", "server.websocket.bind").as_slice()),
    )
    .await;

    let tcp = |bind: String| {
        let overrides = [
            ("server.http.bind", "127.0.0.1:0".to_owned()),
            ("server.tcp.bind", bind),
        ];
        move || {
            App::new()
                .config(listener_config(&overrides))
                .tcp("game", TcpService::new(|_socket: Tcp| async { Ok(()) }))
                .tcp("chat", TcpService::new(|_socket: Tcp| async { Ok(()) }))
        }
    };
    let expected = [
        "App::tcp(\"chat\")".to_owned(),
        format!("both bind TCP {shared}"),
    ];
    check_and_start(tcp(shared.clone()), Some(expected.as_slice())).await;
    check_and_start(tcp("127.0.0.1:0".to_owned()), None).await;
}

struct StartWebSocket;

impl kxed::plugin::Plugin for StartWebSocket {
    async fn start(&mut self, ctx: kxed::plugin::PluginRun) -> kxed::plugin::PluginResult {
        ctx.require_state::<WsRoutes>()?
            .ws("/plugin-socket", |_socket: Ws| async move { Ok(()) })
    }
}

/// 预检只看 `App::ws` 与 `Plugin::routes`；plugin 在 `start` 里才登记的路由让 `server.websocket.bind` 单独绑定，撞车只在 `start` 报出。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plugin_websocket_route_registered_in_start_clashes_only_at_start() {
    let shared = format!("127.0.0.1:{}", released_port());
    let overrides = [
        ("server.http.bind", shared.clone()),
        ("server.websocket.bind", shared.clone()),
    ];
    let app = || {
        App::new()
            .config(listener_config(&overrides))
            .plugin(StartWebSocket)
    };
    let report = app().check_config();
    assert!(report.is_ok(), "{report}");
    let error = app()
        .start()
        .await
        .err()
        .expect("the plugin WebSocket listener must not share the HTTP address");
    let rendered = error_chain(&*error);
    assert!(rendered.contains("server.websocket.bind"), "{rendered}");
    assert!(rendered.contains(&shared), "{rendered}");
}
