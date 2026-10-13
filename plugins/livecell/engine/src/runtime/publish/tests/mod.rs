mod delivery;
mod queue;

use super::super::{ConnectOutcome, ConnectedPage, LivecellRuntime, PageCell};
use super::TopicMessage;
use crate::{
    ClientKind, ClientMessage, ComponentCall, ComponentEvent, Effect, EventContext, Html,
    LiveComponent, LiveError, LiveResult, LivecellLimits, MountContext, MountedPage, RenderContext,
    SessionPush, Viewer, PROTOCOL_VERSION,
};
use kxed_core::testing::EVENT_LIMIT;
use serde_json::json;
use std::sync::{Arc, OnceLock};

const TOPIC: &str = "public:feed";

/// 记下收到的消息值并按 mount 时的 viewer 渲染；`mallory` 的 info 一律被拒。
struct Feed {
    subject: String,
    seen: Vec<i64>,
    runtime: Arc<OnceLock<LivecellRuntime>>,
}

impl LiveComponent for Feed {
    async fn mount(&mut self, context: &mut MountContext<'_>) -> LiveResult {
        context.subscribe(TOPIC);
        self.subject = context
            .viewer()
            .subject()
            .unwrap_or("anonymous")
            .to_string();
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, context: &mut EventContext<'_>) -> LiveResult {
        match event.target.as_str() {
            "quiet" => {
                self.seen.push(0);
                context.skip_render();
            }
            "show" => {}
            "publish" => {
                let runtime = self.runtime.get().expect("runtime installed").clone();
                let queued = runtime
                    .publish(TOPIC, "added", 9)
                    .await
                    .map_err(LiveError::internal)?;
                context.return_value(queued);
            }
            _ => return Err(LiveError::not_found("unknown event")),
        }
        Ok(())
    }

    async fn info(
        &mut self,
        message: &TopicMessage,
        _context: &mut EventContext<'_>,
    ) -> LiveResult {
        if self.subject == "mallory" {
            return Err(LiveError::forbidden("access revoked"));
        }
        assert!(message.is("added"));
        self.seen.push(message.decode()?);
        Ok(())
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::dangerously_from_raw(format!("<p>{} saw {:?}</p>", self.subject, self.seen))
    }
}

/// 只订阅、不实现 info 的页面。
struct Silent;

impl LiveComponent for Silent {
    async fn mount(&mut self, context: &mut MountContext<'_>) -> LiveResult {
        context.subscribe(TOPIC);
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _context: &mut EventContext<'_>,
    ) -> LiveResult {
        Ok(())
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::dangerously_from_raw("<p>silent</p>")
    }
}

fn feed_runtime(limits: LivecellLimits) -> LivecellRuntime {
    let runtime = LivecellRuntime::try_new(limits).unwrap();
    let slot = Arc::new(OnceLock::new());
    slot.set(runtime.clone()).ok();
    runtime
        .page("/feed", move || Feed {
            subject: String::new(),
            seen: Vec::new(),
            runtime: slot.clone(),
        })
        .unwrap();
    runtime.page("/silent", || Silent).unwrap();
    runtime
}

fn command(mounted: &MountedPage, kind: ClientKind, target: &str, revision: u64) -> ClientMessage {
    let calls = match kind {
        ClientKind::Event => vec![ComponentCall {
            method: target.to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        _ => Vec::new(),
    };
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision,
        event_id: format!("{target}-{revision}"),
        kind,
        target: target.to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls,
    }
}

async fn open(
    runtime: &LivecellRuntime,
    path: &str,
    viewer: &Viewer,
) -> (MountedPage, ConnectedPage) {
    let mounted = runtime.mount(path, None, viewer.clone()).await.unwrap();
    let message = command(&mounted, ClientKind::Connect, "connect", mounted.revision);
    match runtime.connect(message, viewer).await.unwrap() {
        ConnectOutcome::Attached(connected) => (mounted, connected),
        ConnectOutcome::Remount(_) => panic!("expected an attached page"),
    }
}

fn cell(runtime: &LivecellRuntime, page: &str) -> Arc<PageCell> {
    runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .get(page)
        .unwrap()
        .clone()
}

async fn next_push(connected: &mut ConnectedPage) -> SessionPush {
    let page = connected.page.clone();
    let receiver = &mut connected.receiver;
    tokio::time::timeout(EVENT_LIMIT, async move {
        loop {
            let push = receiver.recv().await.unwrap();
            if push.applies_to(&page) {
                return push;
            }
        }
    })
    .await
    .expect("push before the deadline")
}

fn morph_html(push: &SessionPush) -> String {
    match push.effect() {
        Some(Effect::Morph { html, .. }) => html,
        other => panic!("expected a page morph, got {other:?}"),
    }
}

async fn until(mut done: impl FnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !done() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("condition before the deadline");
}
