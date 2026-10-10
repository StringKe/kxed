mod browser;
#[cfg(all(feature = "livecell-fly-seaorm", feature = "seaorm-sqlite"))]
mod database;
mod rejected;
mod service;

use browser::{attribute, Browser};
use futures_util::{SinkExt, StreamExt};
use kxed::config::ConfigLoader;
use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::livecell::{
    fly::Panel, ComponentEvent, ComponentFuture, Effect, EventContext, FlyAccountPlugin,
    FlyAccounts, Html, LiveComponent, LivecellPlugin, MountContext, RenderContext,
};
use kxed::plugins::session::SessionPlugin;
use kxed::App;
use serde_json::{json, Value};

/// 账户前缀由 `FlyAccountPlugin` 登记为匿名路径，配置里不再手写，与 `examples/fly-tenant` 一致。
fn fly_config() -> ConfigLoader {
    crate::transport_limits::transport_config(&[])
}
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

struct Page(Arc<AtomicUsize>);

impl LiveComponent for Page {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("public:account-test");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        let count = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        context.return_value(count);
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _: RenderContext<'_>) -> Html {
        Html::text("Protected page")
    }
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(address: SocketAddr, browser: &mut Browser) -> (Socket, Value) {
    let (status, page) = browser.request("GET", "/work", "").await;
    assert_eq!(status, 200);
    let mut request = format!("ws://{address}/_livecell")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("Cookie", browser.cookie().parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let mut frame = json!({
        "version": 1, "kind": "connect", "event_id": "connect", "target": "connect",
        "page": attribute(&page, "data-livecell-page"),
        "connection": attribute(&page, "data-livecell-connection"),
        "csrf": attribute(&page, "data-livecell-csrf"),
        "revision": 0, "payload": {}, "updates": [], "calls": [],
    });
    socket
        .send(Message::Text(frame.to_string().into()))
        .await
        .unwrap();
    let response = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let response: Value = serde_json::from_str(response.to_text().unwrap()).unwrap();
    assert_eq!(response["event_id"], "connect");
    frame["kind"] = json!("event");
    frame["target"] = json!("increment");
    frame["calls"] = json!([{"method": "increment", "params": [], "metadata": {}}]);
    (socket, frame)
}

/// 撤销后的连接只允许先回 unauthorized 回执再关闭，不能带回任何应用数据。
async fn closed_as_unauthorized(socket: &mut Socket) {
    loop {
        let frame = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
            .await
            .expect("revoked connection closes");
        match frame {
            None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return,
            Some(Ok(message)) => {
                let body: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                assert_eq!(body["error"]["code"], "unauthorized", "{body}");
                for key in ["returns", "effects"] {
                    assert!(body[key].as_array().is_none_or(Vec::is_empty), "{body}");
                }
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn logout_and_credential_revocation_stop_websocket_handlers_and_pushes() {
    let directory = Arc::new(service::Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/work", directory.clone()).unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let component_calls = calls.clone();
    let plugin = LivecellPlugin::new();
    Panel::new("admin", "/", accounts.clone())
        .page("work", "Workbench", move || Page(component_calls.clone()))
        .register(&plugin.runtime())
        .unwrap();
    let runtime = plugin.runtime();
    let running = App::new()
        .config(fly_config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(256).unwrap()),
                    accounts.clone(),
                )
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts))
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mut browser = Browser::new(running.http);
    browser.login().await;
    let (mut command_socket, mut command) = connect(running.http, &mut browser).await;
    command["event_id"] = json!("allowed");
    command_socket
        .send(Message::Text(command.to_string().into()))
        .await
        .unwrap();
    let response = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, command_socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let response: Value = serde_json::from_str(response.to_text().unwrap()).unwrap();
    assert_eq!(response["returns"], json!([1]));
    let (mut push_socket, _) = connect(running.http, &mut browser).await;
    browser.logout().await;
    command["event_id"] = json!("after-logout");
    command["revision"] = json!(1);
    command_socket
        .send(Message::Text(command.to_string().into()))
        .await
        .unwrap();
    closed_as_unauthorized(&mut command_socket).await;
    runtime
        .push(
            "public:account-test",
            Effect::Morph {
                target: "private".into(),
                html: "private update".into(),
            },
        )
        .await
        .unwrap();
    closed_as_unauthorized(&mut push_socket).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    browser.login().await;
    let (mut socket, mut frame) = connect(running.http, &mut browser).await;
    directory.0.fetch_add(1, Ordering::SeqCst);
    frame["event_id"] = json!("after-revocation");
    socket
        .send(Message::Text(frame.to_string().into()))
        .await
        .unwrap();
    closed_as_unauthorized(&mut socket).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    running.shutdown().await.unwrap();
}
