#![cfg(feature = "livecell")]

use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellPlugin,
    MountContext, RenderContext,
};
use kxed::{App, RuntimeConfig};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct RoutePage {
    label: &'static str,
    state: String,
}

impl RoutePage {
    fn new(label: &'static str) -> Self {
        Self {
            label,
            state: String::new(),
        }
    }
}

impl LiveComponent for RoutePage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        self.state = format!(
            "label={};path={};pattern={};id={};tail={};query={}",
            self.label,
            context.path(),
            context.route_pattern(),
            context.param("id").unwrap_or(""),
            context.param("tail").unwrap_or(""),
            context.query().unwrap_or("")
        );
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text(&self.state)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn initial_get_uses_the_actual_uri_with_axum_route_patterns() {
    let plugin = LivecellPlugin::new()
        .page("/users/{id}", || RoutePage::new("dynamic"))
        .unwrap()
        .page("/users/new", || RoutePage::new("static"))
        .unwrap()
        .page("/files/{*tail}", || RoutePage::new("tail"))
        .unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .expect("start Livecell route app");

    let dynamic = get(running.http, "/users/alice%20smith?tab=profile").await;
    assert_eq!(dynamic.status, 200, "{}", dynamic.body);
    assert!(dynamic.body.contains(
        "label=dynamic;path=/users/alice%20smith;pattern=/users/{id};id=alice smith;tail=;query=tab=profile"
    ));

    let exact = get(running.http, "/users/new").await;
    assert_eq!(exact.status, 200, "{}", exact.body);
    assert!(exact
        .body
        .contains("label=static;path=/users/new;pattern=/users/new;id=;tail=;query="));

    let tail = get(running.http, "/files/a/b%20c").await;
    assert_eq!(tail.status, 200, "{}", tail.body);
    assert!(tail
        .body
        .contains("label=tail;path=/files/a/b%20c;pattern=/files/{*tail};id=;tail=a/b c;query="));

    running.shutdown().await.expect("shutdown");
}

struct HttpResponse {
    status: u16,
    body: String,
}

async fn get(addr: SocketAddr, path: &str) -> HttpResponse {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("HTTP connect");
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP write");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("HTTP read");
    let response = String::from_utf8(response).expect("UTF-8 HTTP response");
    let (headers, body) = response.split_once("\r\n\r\n").expect("HTTP response head");
    let status = headers
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    HttpResponse {
        status,
        body: body.to_string(),
    }
}
