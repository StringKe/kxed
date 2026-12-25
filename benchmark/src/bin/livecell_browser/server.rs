use futures_util::{SinkExt, StreamExt};
use kxed::App;
use kxed::app::Running;
use kxed::config::ConfigLoader;
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, LivecellPlugin, RenderCtx,
    RenderSsr,
};
use kxed::view::view;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

pub(crate) const PAGE_PATH: &str = "/counter";
pub(crate) const FORM_PATH: &str = "/form";

struct Form;

impl LiveComponent for Form {
    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        use kxed::plugins::livecell::sdui::{
            Cascader, MaskInput, NumberInput, SchemaRender, TagsInput,
        };
        (
            ctx.render(MaskInput::make("phone", "999 9999 9999").unmasked()),
            ctx.render(Cascader::make("region")),
            ctx.render(NumberInput::make("quantity").step("0.5")),
            ctx.render(
                TagsInput::make("tags")
                    .tags(["a", "b"])
                    .split_keys(["Enter"]),
            ),
        )
    }
}

struct Counter {
    count: u64,
}

impl LiveComponent for Counter {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "increment" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.count += 1;
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        let count = self.count;
        view! {
            <div>
                <span id="bench-count">{format!("count={count}.")}</span>
                <button type="button" id="bench-increment" data-livecell-click="increment">"+"</button>
            </div>
        }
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
        let plugin = LivecellPlugin::new()
            .page(FORM_PATH, || Form)
            .map_err(text)?
            .page(PAGE_PATH, || Counter { count: 0 })
            .map_err(text)?;
        let running = App::new()
            .config(loader)
            .plugin(plugin)
            .start()
            .await
            .map_err(text)?;
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(text)?;
        let echo = listener.local_addr().map_err(text)?;
        let echo_task = tokio::spawn(async move {
            let ws_cfg =
                WebSocketConfig::default().read_buffer_size(kxed_bench::WEBSOCKET_READ_BUFFER);
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut peek = [0u8; 20];
                    let Ok(n) = stream.peek(&mut peek).await else {
                        return;
                    };
                    if peek[..n].starts_with(b"GET /echo-probe") {
                        let mut buf = [0u8; 1024];
                        let _ = stream.read(&mut buf).await;
                        let html = "<!doctype html><title>Echo</title>";
                        let reply = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            html.len(),
                            html
                        );
                        let _ = stream.write_all(reply.as_bytes()).await;
                        return;
                    }
                    let Ok(mut socket) =
                        tokio_tungstenite::accept_async_with_config(stream, Some(ws_cfg)).await
                    else {
                        return;
                    };
                    while let Some(Ok(message)) = socket.next().await {
                        if let Message::Text(_) | Message::Binary(_) = message
                            && socket.send(message).await.is_err()
                        {
                            break;
                        }
                    }
                });
            }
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

pub(crate) fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
