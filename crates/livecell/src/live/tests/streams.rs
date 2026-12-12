//! 组件的流：声明按 key 对账、元素交给 `on_stream`、收件箱满时把本页标记为落后并重开流、重挂后声明的流只有一条且一次性的流不重启。

use super::until;
use crate::{
    ClientKind, ClientMessage, ComponentCall, ComponentEvent, ConnectOutcome, EventCtx,
    LiveComponent, LiveResult, LivecellRuntime, MountedPage, RenderCtx, RenderSink, StreamItem,
    StreamSpec, Viewer, PROTOCOL_VERSION,
};
use futures_util::{Stream, StreamExt};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, Semaphore};

/// 每次真正开始读的流在这里登记一个发送端；流被丢弃后发送端 `is_closed`。
#[derive(Default)]
struct Hub {
    opened: Mutex<Vec<(String, mpsc::UnboundedSender<Value>)>>,
    log: Mutex<Vec<String>>,
    /// `on_stream` 每处理一项先取一个许可；测试不放许可时组件卡住，收件箱随之堆积。
    gate: Option<Semaphore>,
}

impl Hub {
    fn opened(&self, key: &str) -> Vec<mpsc::UnboundedSender<Value>> {
        let opened = self.opened.lock().unwrap();
        opened
            .iter()
            .filter(|(opened, _)| opened == key)
            .map(|(_, sender)| sender.clone())
            .collect()
    }

    fn live(&self, key: &str) -> usize {
        self.opened(key)
            .iter()
            .filter(|sender| !sender.is_closed())
            .count()
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

fn feed(hub: &Arc<Hub>, key: String) -> impl Stream<Item = LiveResult<Value>> + Send + 'static {
    let hub = Arc::clone(hub);
    futures_util::stream::once(async move {
        let (sender, receiver) = mpsc::unbounded_channel();
        hub.opened.lock().unwrap().push((key, sender));
        receiver
    })
    .flat_map(|receiver| {
        futures_util::stream::unfold(receiver, |mut receiver| async move {
            receiver.recv().await.map(|value| (Ok(value), receiver))
        })
    })
}

struct Streamer {
    tenant: String,
    hub: Arc<Hub>,
}

impl LiveComponent for Streamer {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "switch" => self.tenant = event.payload.as_str().unwrap_or_default().to_owned(),
            "import" => ctx.start_stream(StreamSpec::new(
                "import",
                feed(&self.hub, "import".to_owned()),
            )),
            _ => {}
        }
        Ok(())
    }

    fn streams(&self) -> Vec<StreamSpec> {
        let key = format!("feed:{}", self.tenant);
        vec![StreamSpec::new(key.clone(), feed(&self.hub, key))]
    }

    async fn on_stream(&mut self, item: StreamItem, _ctx: &mut EventCtx<'_>) -> LiveResult {
        if let Some(gate) = &self.hub.gate {
            gate.acquire().await.expect("gate").forget();
        }
        let (key, value) = item.into_parts();
        self.hub.log.lock().unwrap().push(format!("{key}={value}"));
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<p>");
        sink.buf.push_escaped(&self.tenant);
        sink.buf.push_static("</p>");
    }
}

fn runtime(hub: &Arc<Hub>) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    let hub = Arc::clone(hub);
    runtime
        .page("/feed", move || Streamer {
            tenant: "a".to_owned(),
            hub: Arc::clone(&hub),
        })
        .unwrap();
    runtime
}

fn message(page: &MountedPage, kind: ClientKind, event_id: &str, revision: u64) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: page.connection.clone(),
        page: page.page.clone(),
        guard: None,
        csrf: page.csrf.clone(),
        revision,
        event_id: event_id.to_owned(),
        kind,
        target: "/feed".to_owned(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    }
}

fn call(page: &MountedPage, method: &str, params: Vec<Value>, revision: u64) -> ClientMessage {
    let mut event = message(page, ClientKind::Event, method, revision);
    event.target = method.to_owned();
    event.calls = vec![ComponentCall {
        method: method.to_owned(),
        params,
        metadata: json!({}),
    }];
    event
}

#[tokio::test]
async fn declared_streams_deliver_to_on_stream_and_follow_the_component_state() {
    let hub = Arc::new(Hub::default());
    let runtime = runtime(&hub);
    let viewer = Viewer::anonymous();
    let page = runtime.mount("/feed", None, viewer.clone()).await.unwrap();
    until(|| hub.live("feed:a") == 1).await;
    hub.opened("feed:a")[0].send(json!(1)).unwrap();
    until(|| hub.log() == ["feed:a=1"]).await;

    runtime
        .handle(call(&page, "switch", vec![json!("b")], 0), &viewer)
        .await
        .unwrap();
    until(|| hub.live("feed:b") == 1 && hub.live("feed:a") == 0).await;
    assert_eq!(
        hub.opened("feed:a").len(),
        1,
        "a key that stays declared is not reopened"
    );
    runtime.drop_page(&page.page).await.unwrap();
    until(|| hub.live("feed:b") == 0).await;
}

/// 组件卡住时生产端最多在收件箱里堆 32 项；再多一项时这条流被丢弃、本页标记为落后，随后按声明重开。
#[tokio::test]
async fn a_full_inbox_marks_the_page_lagged_and_reopens_the_stream() {
    let hub = Arc::new(Hub {
        gate: Some(Semaphore::new(0)),
        ..Hub::default()
    });
    let runtime = runtime(&hub);
    let viewer = Viewer::anonymous();
    let page = runtime.mount("/feed", None, viewer.clone()).await.unwrap();
    let outcome = runtime
        .connect(message(&page, ClientKind::Connect, "connect", 0), &viewer)
        .await
        .unwrap();
    let ConnectOutcome::Attached(connected) = outcome else {
        panic!("a live page attaches");
    };
    until(|| hub.live("feed:a") == 1).await;
    let sender = hub.opened("feed:a")[0].clone();
    for value in 0..64 {
        let _ = sender.send(json!(value));
    }
    until(|| sender.is_closed()).await;
    hub.gate.as_ref().unwrap().add_permits(64);
    let mut receiver = connected.receiver;
    loop {
        let push = receiver.recv().await.unwrap();
        if push.applies_to(&page.page) && push.is_lagged() {
            break;
        }
    }
    let delivered = hub.log().len();
    assert!(
        delivered <= crate::runtime::STREAM_INBOX + 1,
        "{delivered} items reached on_stream before the page was marked lagged"
    );
    until(|| hub.live("feed:a") == 1).await;
    assert_eq!(hub.opened("feed:a").len(), 2);
    runtime.drop_page(&page.page).await.unwrap();
}

#[tokio::test]
async fn a_remounted_page_has_one_declared_stream_and_no_one_shot_stream() {
    let hub = Arc::new(Hub::default());
    let runtime = runtime(&hub);
    let viewer = Viewer::anonymous();
    let page = runtime.mount("/feed", None, viewer.clone()).await.unwrap();
    runtime
        .handle(call(&page, "import", Vec::new(), 0), &viewer)
        .await
        .unwrap();
    until(|| hub.live("import") == 1 && hub.live("feed:a") == 1).await;

    let mut remount = message(&page, ClientKind::Remount, "remount", 1);
    remount.connection = "stale-connection".to_owned();
    remount.csrf = "stale-csrf".to_owned();
    let remounted = runtime
        .remount(remount, &viewer, Some(&page.session))
        .await
        .unwrap();
    until(|| hub.live("import") == 0 && hub.opened("feed:a").len() == 2 && hub.live("feed:a") == 1)
        .await;
    assert_eq!(
        hub.opened("import").len(),
        1,
        "the one-shot stream is not restarted"
    );
    runtime.drop_page(&remounted.response.page).await.unwrap();
}
