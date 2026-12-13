mod load_async;
mod streams;

use crate::{
    ClientKind, ClientMessage, ComponentEvent, ConnectOutcome, ConnectedPage, Effect, EventCtx,
    LiveComponent, LiveResult, LivecellRuntime, MountCtx, MountedPage, RenderCtx, ServerMessage,
    TopicMessage, Viewer, PROTOCOL_VERSION,
};
use kxed_core::testing::EVENT_LIMIT;
use serde_json::json;
use std::sync::{Arc, Mutex};

type Setup = Arc<dyn Fn(&mut MountCtx<'_>) + Send + Sync>;

/// mount 时按测试给的 `setup` 登记加载，`info` 收到的每条结果记成 `key=value` 并写进共享日志。
struct Loader {
    setup: Setup,
    seen: Vec<String>,
    log: Arc<Mutex<Vec<String>>>,
}

impl LiveComponent for Loader {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        (self.setup)(ctx);
        Ok(())
    }

    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    async fn info(&mut self, message: &TopicMessage, _ctx: &mut EventCtx<'_>) -> LiveResult {
        assert_eq!(message.topic, "", "load results carry no topic");
        let entry = format!("{}={}", message.name, message.decode::<String>()?);
        self.log.lock().unwrap().push(entry.clone());
        self.seen.push(entry);
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        let body = if self.seen.is_empty() {
            "loading".to_owned()
        } else {
            self.seen.join(",")
        };
        (
            crate::PreEscaped("<p>"),
            crate::PreEscaped(body),
            crate::PreEscaped("</p>"),
        )
    }
}

fn loader_runtime(
    setup: impl Fn(&mut MountCtx<'_>) + Send + Sync + 'static,
) -> (LivecellRuntime, Arc<Mutex<Vec<String>>>) {
    let runtime = LivecellRuntime::default();
    let setup: Setup = Arc::new(setup);
    let log = Arc::new(Mutex::new(Vec::new()));
    let shared = Arc::clone(&log);
    runtime
        .page("/load", move || Loader {
            setup: Arc::clone(&setup),
            seen: Vec::new(),
            log: Arc::clone(&shared),
        })
        .unwrap();
    (runtime, log)
}

fn connect_message(mounted: &MountedPage) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "connect".to_string(),
        kind: ClientKind::Connect,
        target: "connect".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    }
}

async fn connect(
    runtime: &LivecellRuntime,
    mounted: &MountedPage,
    viewer: &Viewer,
) -> ConnectedPage {
    match runtime
        .connect(connect_message(mounted), viewer)
        .await
        .unwrap()
    {
        ConnectOutcome::Attached(connected) => connected,
        ConnectOutcome::Remount(_) => panic!("expected an attached page"),
    }
}

fn morphs(response: &ServerMessage) -> Vec<String> {
    response
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.clone()),
            _ => None,
        })
        .collect()
}

async fn next_morph(connected: &mut ConnectedPage) -> String {
    let page = connected.page.clone();
    let receiver = &mut connected.receiver;
    let push = tokio::time::timeout(EVENT_LIMIT, async move {
        loop {
            let push = receiver.recv().await.unwrap();
            if push.applies_to(&page) {
                return push;
            }
        }
    })
    .await
    .expect("push before the deadline");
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
