use super::run;
use crate::forward::{LcHeader, LcOp, LivecellForward};
use crate::mesh::scripted::{connect_message, forward_on, ScriptedMesh};
use crate::mesh::{MeshInbound, OwnerId};
use axum::extract::ws::{Message, Utf8Bytes};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{ConnectionSink, Reject, RequestContext, Uid, Ws};
use kxed_livecell::{ClientMessage, Viewer};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch, Notify};

const OWNER: OwnerId = OwnerId::new(1);
const RELAY: OwnerId = OwnerId::new(2);

#[derive(Default)]
struct Browser {
    frames: Mutex<Vec<String>>,
    written: Notify,
}

impl Browser {
    fn push(&self, text: Utf8Bytes) -> Result<(), Reject> {
        self.frames.lock().unwrap().push(text.to_string());
        self.written.notify_one();
        Ok(())
    }

    /// 第 `index` 条写给浏览器的帧（从 0 计）。
    async fn frame(&self, index: usize) -> Value {
        let wait = async {
            loop {
                let notified = self.written.notified();
                if let Some(text) = self.frames.lock().unwrap().get(index) {
                    return serde_json::from_str::<Value>(text).unwrap();
                }
                notified.await;
            }
        };
        tokio::time::timeout(EVENT_LIMIT, wait)
            .await
            .unwrap_or_else(|_| panic!("no frame {index} in {:?}", self.frames.lock().unwrap()))
    }
}

impl ConnectionSink for Browser {
    fn request_context(&self) -> Option<&RequestContext> {
        None
    }
    fn send_bytes(&self, _: Bytes) -> Result<(), Reject> {
        Ok(())
    }
    fn send_text(&self, text: Utf8Bytes) -> Result<(), Reject> {
        self.push(text)
    }
    fn send_text_wait(&self, text: Utf8Bytes) -> BoxFuture<'_, Result<(), Reject>> {
        Box::pin(async move { self.push(text) })
    }
    fn bind(&self, _: Uid) -> Result<(), Reject> {
        Ok(())
    }
    fn unbind(&self) -> Result<(), Reject> {
        Ok(())
    }
    fn join(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }
    fn leave(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }
    fn close(&self) -> Result<(), Reject> {
        Ok(())
    }
    fn terminate(&self) {}
    fn is_terminated(&self) -> bool {
        false
    }
}

/// 代理会话完成握手后，owner 在 plugin drain 中回收全部 attachment 并回告接入节点。
async fn drained_session(
    recovery: bool,
) -> (
    Arc<Browser>,
    mpsc::UnboundedSender<Message>,
    Arc<ScriptedMesh>,
    tokio::task::JoinHandle<()>,
) {
    let owner_mesh = ScriptedMesh::new(OWNER, vec![OWNER, RELAY]);
    let owner = Arc::new(forward_on(owner_mesh.clone()));
    let relay_mesh = ScriptedMesh::new(RELAY, vec![OWNER, RELAY]);
    let relay = Arc::new(forward_on(relay_mesh.clone()));
    relay.runtime().set_recovery_enabled(recovery);
    let page = owner
        .runtime()
        .mount("/probe", None, Viewer::anonymous())
        .await
        .unwrap();
    let raw = connect_message(&page).to_vec();
    let message: ClientMessage = serde_json::from_slice(&raw).unwrap();
    let browser = Arc::new(Browser::default());
    let (inbound, frames) = mpsc::unbounded_channel::<Message>();
    let stream = futures_util::stream::unfold(frames, |mut frames| async move {
        frames.recv().await.map(|frame| (Ok(frame), frames))
    });
    let (shutdown, stop) = watch::channel(false);
    let (socket, pump) = Ws::with_read_pump(stream, browser.clone(), stop, None);
    tokio::spawn(pump);
    let session = tokio::spawn({
        let relay: Arc<LivecellForward> = relay.clone();
        async move {
            let _host_keeps_the_connection = shutdown;
            run(
                socket,
                relay.runtime(),
                relay,
                OWNER,
                Viewer::anonymous(),
                message,
                raw,
            )
            .await
            .unwrap();
        }
    });
    relay_mesh.asked.notified().await;
    let (_, connect, payload) = relay_mesh.take_asks().remove(0);
    let reply = Arc::new(owner.inbound())
        .on_ask_parts(MeshInbound::new(Some(RELAY), connect, payload))
        .await
        .expect("owner reply");
    relay_mesh.answer(Ok(reply));
    assert_eq!(
        browser.frame(0).await["page"],
        json!(page.page),
        "the handshake reaches the browser"
    );

    owner.attachments().reap_all();
    let detach = owner_mesh
        .take_tells()
        .into_iter()
        .find(|(target, header, _)| {
            *target == RELAY
                && LcHeader::decode(header).is_ok_and(|header| header.op == LcOp::Detach)
        })
        .expect("the owner announces the eviction");
    relay
        .clone()
        .on_socket_tell(MeshInbound::new(Some(OWNER), detach.1, Bytes::new()))
        .unwrap();
    (browser, inbound, relay_mesh, session)
}

fn remount_reason(frame: &Value) -> Option<&str> {
    frame["effects"]
        .as_array()?
        .iter()
        .find(|effect| effect["kind"] == "remount")?["reason"]
        .as_str()
}

/// recovery 开启：owner drain 后连接保持，先推一条 unavailable 重挂信号，下一条命令不再转发，同样回 unavailable 并回显 event_id。
#[tokio::test]
async fn a_drained_owner_leaves_the_proxied_socket_open_and_answers_with_unavailable_remounts() {
    let (browser, inbound, relay_mesh, session) = drained_session(true).await;
    let pushed = browser.frame(1).await;
    assert_eq!(remount_reason(&pushed), Some("unavailable"), "{pushed}");
    assert!(pushed.get("event_id").is_none(), "{pushed}");

    let command = json!({"version": 1, "kind": "event", "event_id": "after-drain", "target": "x", "revision": 1, "page": pushed["page"]});
    inbound
        .send(Message::Text(command.to_string().into()))
        .unwrap();
    let answered = browser.frame(2).await;
    assert_eq!(remount_reason(&answered), Some("unavailable"), "{answered}");
    assert_eq!(answered["event_id"], "after-drain");
    assert!(
        relay_mesh.take_asks().is_empty(),
        "the command is not forwarded to the drained owner"
    );
    tokio::time::timeout(EVENT_LIMIT, session)
        .await
        .expect("the session ends after answering")
        .unwrap();
}

/// recovery 关闭：按合同断开连接，由浏览器重连，不推重挂信号。
#[tokio::test]
async fn without_recovery_a_drained_owner_closes_the_proxied_socket() {
    let (browser, _inbound, _relay_mesh, session) = drained_session(false).await;
    tokio::time::timeout(EVENT_LIMIT, session)
        .await
        .expect("the session closes")
        .unwrap();
    assert_eq!(
        browser.frames.lock().unwrap().len(),
        1,
        "only the handshake was written"
    );
}
