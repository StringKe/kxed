use kxed::axum;
use kxed::axum::extract::ws::{Message, WebSocketUpgrade};
use kxed::axum::response::Response;
use kxed::axum::routing::get;
use kxed::plugins::livecell::elements::{HtmlButton, HtmlDiv, HtmlSpan, ToHtml};
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LiveError, LivecellPlugin,
    RenderContext,
};
use kxed::{App, ConfigLoader, Running, RuntimeConfig};
use std::net::SocketAddr;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub(crate) const PAGE_PATH: &str = "/counter";

struct Counter {
    count: u64,
}

impl LiveComponent for Counter {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if event.target != "increment" {
                return Err(LiveError::not_found(format!(
                    "unknown event {}",
                    event.target
                )));
            }
            self.count += 1;
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        HtmlDiv::new()
            .child(
                HtmlSpan::new()
                    .id("bench-count")
                    .child(Html::text(&format!("count={}.", self.count))),
            )
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .id("bench-increment")
                    .data("livecell-click", "increment")
                    .child(Html::text("+")),
            )
            .to_html()
    }
}

pub(crate) struct Servers {
    pub livecell: SocketAddr,
    pub echo: SocketAddr,
    running: Running,
    echo_task: JoinHandle<()>,
}

impl Servers {
    pub(crate) async fn start() -> Result<Self, String> {
        let mut loader = ConfigLoader::testing()
            .with_override("tasks.storage.url", "sqlite::memory:")
            .map_err(text)?;
        for key in [
            "fabric.cluster.bind",
            "fabric.gossip.bind",
            "server.http.bind",
        ] {
            loader = loader.with_override(key, "127.0.0.1:0").map_err(text)?;
        }
        let config = RuntimeConfig::from_repository(loader.load().map_err(text)?).map_err(text)?;
        let plugin = LivecellPlugin::new()
            .page(PAGE_PATH, || Counter { count: 0 })
            .map_err(text)?;
        let running = App::new()
            .runtime_config(config)
            .plugin(plugin)
            .start()
            .await
            .map_err(text)?;
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(text)?;
        let echo = listener.local_addr().map_err(text)?;
        let router = axum::Router::new().route("/echo", get(echo_socket));
        let echo_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(Self {
            livecell: running.http_addr(),
            echo,
            running,
            echo_task,
        })
    }

    pub(crate) async fn stop(self) -> Result<(), String> {
        self.echo_task.abort();
        self.running.shutdown().await.map_err(text)
    }
}

async fn echo_socket(upgrade: WebSocketUpgrade) -> Response {
    let upgrade = upgrade.read_buffer_size(kxed_bench::WEBSOCKET_READ_BUFFER);
    upgrade.on_upgrade(|mut socket| async move {
        while let Some(Ok(message)) = socket.recv().await {
            if let Message::Text(_) | Message::Binary(_) = message {
                if socket.send(message).await.is_err() {
                    break;
                }
            }
        }
    })
}

pub(crate) fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
