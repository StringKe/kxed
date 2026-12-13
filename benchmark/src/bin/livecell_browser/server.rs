use kxed::app::Running;
use kxed::axum;
use kxed::axum::extract::ws::{Message, WebSocketUpgrade};
use kxed::axum::response::Response;
use kxed::axum::routing::get;
use kxed::config::ConfigLoader;
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, LivecellPlugin, RenderCtx,
    RenderSink, RenderSsr as _,
};
use kxed::view::view;
use kxed::App;
use std::net::SocketAddr;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub(crate) const PAGE_PATH: &str = "/counter";
pub(crate) const FORM_PATH: &str = "/form";

struct Form;

impl LiveComponent for Form {
    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        use kxed::plugins::livecell::sdui::{
            Cascader, MaskInput, NumberInput, SchemaRender, TagsInput,
        };
        ctx.render(MaskInput::make("phone", "999 9999 9999").unmasked(), sink);
        ctx.render(Cascader::make("region"), sink);
        ctx.render(NumberInput::make("quantity").step("0.5"), sink);
        ctx.render(
            TagsInput::make("tags")
                .tags(["a", "b"])
                .split_keys(["Enter"]),
            sink,
        );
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

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let count = self.count;
        view! {
            <div>
                <span id="bench-count">{format!("count={count}.")}</span>
                <button type="button" id="bench-increment" data-livecell-click="increment">"+"</button>
            </div>
        }
        .render_to(sink);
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
        let router = axum::Router::new()
            .route(
                "/echo-probe",
                get(|| async { axum::response::Html("<!doctype html><title>Echo</title>") }),
            )
            .route("/echo", get(echo_socket));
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
