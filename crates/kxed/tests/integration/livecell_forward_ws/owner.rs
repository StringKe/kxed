//! WS 代理用例的 owner 替身与 fabric peer：用真实 `ServerMessage` JSON 应答代理握手与消息，记录 op 次数、握手携带的回推通道号与接入节点 epoch。

use super::support;
use kxed_runtime::fabric::{
    AskHandlerError, EnvelopeParts, FabricHandle, FabricSettings, InboundMode, MailboxHandler,
    NodeId, ProcessCapabilities, ReplyParts,
};
use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 脚本化 owner：用真实 `ServerMessage` JSON 应答代理握手与消息，记录 op 次数与握手携带的回推通道号供断言与手动回推。
pub(crate) struct WsOwner {
    seen: Mutex<Vec<&'static str>>,
    channel: Mutex<Option<u64>>,
    epoch: Mutex<Option<Value>>,
    connect_delay: Mutex<Duration>,
}

impl WsOwner {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            seen: Mutex::new(Vec::new()),
            channel: Mutex::new(None),
            epoch: Mutex::new(None),
            connect_delay: Mutex::new(Duration::ZERO),
        })
    }

    /// 模拟负载高的 owner：已登记握手但回复晚于接入节点的 ask 超时。
    pub(crate) fn delay_connect(&self, delay: Duration) {
        *self.connect_delay.lock().unwrap() = delay;
    }

    fn count(&self, op: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|seen| **seen == op)
            .count()
    }

    pub(crate) fn channel(&self) -> Option<u64> {
        *self.channel.lock().unwrap()
    }

    /// 接入节点在握手信封中写入的 epoch：owner 回推时必须原样带回，供接入节点区分当前进程连接与重启前前代连接的残留推送。
    pub(crate) fn epoch(&self) -> Value {
        self.epoch.lock().unwrap().clone().expect("connect epoch")
    }

    pub(crate) async fn wait_for(&self, op: &str, minimum: usize) {
        let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
        while self.count(op) < minimum {
            assert!(
                tokio::time::Instant::now() < deadline,
                "owner never saw {op}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

fn reply(metadata: &'static str, body: Value) -> ReplyParts {
    let metadata = bytes::Bytes::from_static(metadata.as_bytes());
    ReplyParts::segmented(metadata, bytes::Bytes::from(body.to_string())).expect("owner reply")
}

fn owner_frame(request: &[u8], revision: u64) -> Value {
    // ask payload 是浏览器原始帧：owner 从中取 page 与 event_id 回显。
    let frame: Value = serde_json::from_slice(request).expect("client frame");
    json!({
        "version": 1,
        "page": frame["page"],
        "event_id": frame["event_id"],
        "revision": revision,
        "effects": [],
    })
}

impl MailboxHandler for WsOwner {
    fn on_tell(&self, _env: kxed_runtime::fabric::Envelope) {}

    fn admit_parts(
        &self,
        _mode: InboundMode,
        _parts: &EnvelopeParts,
    ) -> Result<(), kxed_runtime::fabric::Reject> {
        Ok(())
    }

    fn admit_envelope_parts(
        &self,
        _mode: InboundMode,
        _parts: &mut EnvelopeParts,
    ) -> Result<(), kxed_runtime::fabric::Reject> {
        Ok(())
    }
    fn on_ask(
        &self,
        _env: kxed_runtime::fabric::Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<bytes::Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Err(AskHandlerError::TooLarge) })
    }

    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        const META_OK: &str = r#"{"Inline":{"http_status":200,"session":null}}"#;
        let header: Value = serde_json::from_slice(parts.metadata()).expect("LcHeader JSON");
        let op = header["op"].as_str().unwrap_or_default().to_string();
        let channel = header["channel"].as_u64().unwrap_or_default();
        let payload = parts.envelope().payload.clone();
        match op.as_str() {
            "Connect" => {
                *self.channel.lock().unwrap() = Some(channel);
                *self.epoch.lock().unwrap() = Some(header["epoch"].clone());
                self.seen.lock().unwrap().push("Connect");
                let body = owner_frame(&payload, 7);
                let delay = *self.connect_delay.lock().unwrap();
                Box::pin(async move {
                    tokio::time::sleep(delay).await;
                    Ok(reply(META_OK, body))
                })
            }
            "Message" => {
                self.seen.lock().unwrap().push("Message");
                let body = owner_frame(&payload, 8);
                Box::pin(async move { Ok(reply(META_OK, body)) })
            }
            "Detach" => {
                self.seen.lock().unwrap().push("Detach");
                Box::pin(async move { Ok(reply(META_OK, json!(null))) })
            }
            _ => Box::pin(async move { Ok(reply(META_OK, json!(null))) }),
        }
    }

    fn route_tell_parts(&self, parts: EnvelopeParts) -> Result<(), kxed_runtime::fabric::Reject> {
        // mesh 控制帧不带 metadata：解析失败的一律忽略。
        let Ok(header) = serde_json::from_slice::<Value>(parts.metadata()) else {
            return Ok(());
        };
        match header["op"].as_str() {
            Some("Message") if parts.envelope().payload.is_empty() => {
                self.seen.lock().unwrap().push("Keepalive");
            }
            Some("Detach") => self.seen.lock().unwrap().push("Detach"),
            _ => {}
        }
        Ok(())
    }
}

pub(crate) async fn ws_peer_fabric(node: u128, owner: Arc<WsOwner>) -> FabricHandle {
    let (cluster_addr, gossip_addr) =
        (support::ephemeral_loopback(), support::ephemeral_loopback());
    let config = FabricSettings {
        node_id: NodeId(node),
        generation: 1,
        cluster_id: crate::support::cluster_id(),
        capabilities: ProcessCapabilities::PUBLIC_CONNECTIONS,
        cluster_bind: cluster_addr,
        gossip_bind: gossip_addr,
        cluster_advertise: cluster_addr,
        gossip_advertise: gossip_addr,
        seeds: vec![],
        placement_quorum: 1,
        retire_timeout: std::time::Duration::from_secs(3),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
        ..FabricSettings::standalone_default()
    };
    FabricHandle::boot(config, owner).await.expect("peer boot")
}
