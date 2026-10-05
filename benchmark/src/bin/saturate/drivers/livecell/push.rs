use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::plugins::livecell::{
    ClientKind, ClientMessage, ComponentEvent, ComponentFuture, ConnectOutcome, ConnectedPage,
    EventContext, Html, LiveComponent, LiveError, LivecellRuntime, MountContext, RenderContext,
    Viewer, PROTOCOL_VERSION,
};
use kxed::serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast::error::TryRecvError;

const TOPIC: &str = "public:feed";
const SESSIONS: usize = 8;
/// 64 条即满 16MiB，字节预算先于 128 条的条数上限触发。
const PUSH_BYTES: usize = 256 * 1024;

struct Feed;

impl LiveComponent for Feed {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe(TOPIC);
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Err(LiveError::not_found("the feed accepts no events")) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::dangerously_from_raw("<div id=\"feed\"></div>")
    }
}

async fn connect(runtime: &LivecellRuntime, index: usize) -> Result<ConnectedPage, String> {
    let viewer = Viewer::authenticated(format!("viewer-{index}"));
    let mounted = runtime
        .mount("/feed", None, viewer.clone())
        .await
        .map_err(|error| format!("mount: {error:?}"))?;
    let message = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: mounted.guard.clone(),
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: format!("connect-{index}"),
        kind: ClientKind::Connect,
        target: "connect".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
    };
    match runtime.connect(message, &viewer).await {
        Ok(ConnectOutcome::Attached(page)) => Ok(page),
        Ok(_) => Err("connect asked for a remount".into()),
        Err(error) => Err(format!("connect: {error:?}")),
    }
}

/// 默认预算下持续向一半从不读取的 session 推送 64KiB morph：未读通道到 16MiB 后改投落后标记，
/// 另一半持续读取的 session 照常收到推送；撤负载后清空未读通道，再推一次必须原样送达。
pub(in crate::drivers) async fn session_push(window: Duration) -> Result<Report, String> {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/feed", || Feed)
        .map_err(|error| error.to_string())?;
    let mut stalled = Vec::new();
    let mut readers = Vec::new();
    for index in 0..SESSIONS {
        let mut page = connect(&runtime, index).await?;
        if index % 2 == 0 {
            stalled.push(page);
        } else {
            readers.push(tokio::spawn(async move {
                while page.receiver.recv().await.is_ok() {}
            }));
        }
    }
    let stalled = Arc::new(Mutex::new(stalled));
    let html = Html::dangerously_from_raw(format!("<div>{}</div>", "x".repeat(PUSH_BYTES)));
    let load = {
        let runtime = runtime.clone();
        move || -> LoadFuture {
            let (runtime, html) = (runtime.clone(), html.clone());
            Box::pin(async move {
                let before = runtime.stats().session_push_lagged;
                runtime
                    .realtime(TOPIC, "feed", html)
                    .await
                    .map_err(|error| format!("push: {error:?}"))?;
                tokio::task::yield_now().await;
                if runtime.stats().session_push_lagged > before {
                    Ok(Outcome::Rejected)
                } else {
                    Ok(Outcome::Accepted)
                }
            })
        }
    };
    let probe = {
        let (runtime, stalled) = (runtime.clone(), stalled.clone());
        async move {
            let mut pages =
                std::mem::take(&mut *stalled.lock().unwrap_or_else(|poison| poison.into_inner()));
            for page in &mut pages {
                while !matches!(page.receiver.try_recv(), Err(TryRecvError::Empty)) {}
            }
            runtime
                .realtime(
                    TOPIC,
                    "feed",
                    Html::dangerously_from_raw("<div>probe</div>"),
                )
                .await
                .map_err(|error| format!("probe push: {error:?}"))?;
            for page in &mut pages {
                let push = tokio::time::timeout(Duration::from_secs(1), page.receiver.recv())
                    .await
                    .map_err(|_| "a drained session received nothing".to_string())?
                    .map_err(|error| format!("a drained session: {error}"))?;
                if push.is_lagged() {
                    return Err("a drained session still received the lagged marker".into());
                }
            }
            Ok(())
        }
    };
    let plan = Plan {
        concurrency: 8,
        p99_limit: Duration::from_millis(100),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    for reader in readers {
        reader.abort();
    }
    report
}
