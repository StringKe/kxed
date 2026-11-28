//! 转发回推驱动的 owner 替身：一个裸 fabric 节点，回答代理握手并记下回推通道号与接入节点 epoch。

use kxed::serde_json::{json, Value};
use kxed_runtime::fabric::{
    AskHandlerError, Envelope, EnvelopeParts, FabricHandle, FabricSettings, InboundMode,
    MailboxHandler, NodeId, ProcessCapabilities, Reject, ReplyParts,
};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

const META_OK: &str = r#"{"Inline":{"http_status":200,"session":null}}"#;

#[derive(Default)]
pub(super) struct Owner {
    attached: Mutex<Option<(u64, Value)>>,
}

impl Owner {
    /// 最近一次握手的回推通道号与接入节点 epoch。
    pub(super) fn attachment(&self) -> Option<(u64, Value)> {
        self.attached
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }
}

fn reply(body: Value) -> Result<ReplyParts, AskHandlerError> {
    ReplyParts::segmented(
        bytes::Bytes::from_static(META_OK.as_bytes()),
        bytes::Bytes::from(body.to_string()),
    )
    .map_err(|_| AskHandlerError::TooLarge)
}

impl MailboxHandler for Owner {
    fn on_tell(&self, _envelope: Envelope) {}

    fn admit_parts(&self, _mode: InboundMode, _parts: &EnvelopeParts) -> Result<(), Reject> {
        Ok(())
    }

    fn admit_envelope_parts(
        &self,
        _mode: InboundMode,
        _parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        Ok(())
    }

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<bytes::Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Err(AskHandlerError::TooLarge) })
    }

    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        let header: Value = kxed::serde_json::from_slice(parts.metadata()).unwrap_or_default();
        let frame: Value =
            kxed::serde_json::from_slice(&parts.envelope().payload).unwrap_or_default();
        if header["op"] == "Connect" {
            let channel = header["channel"].as_u64().unwrap_or_default();
            *self
                .attached
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) =
                Some((channel, header["epoch"].clone()));
        }
        let body = json!({
            "version": 1, "page": frame["page"], "event_id": frame["event_id"], "revision": 1, "effects": [],
        });
        Box::pin(async move { reply(body) })
    }

    fn route_tell_parts(&self, _parts: EnvelopeParts) -> Result<(), Reject> {
        Ok(())
    }
}

fn ephemeral() -> Result<SocketAddr, String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|error| error.to_string())?;
    listener.local_addr().map_err(|error| error.to_string())
}

pub(super) async fn boot(owner: Arc<Owner>) -> Result<FabricHandle, String> {
    let (cluster, gossip) = (ephemeral()?, ephemeral()?);
    let config = FabricSettings {
        node_id: NodeId(0xBEEF),
        generation: 1,
        cluster_id: "kxed".to_string(),
        capabilities: ProcessCapabilities::PUBLIC_CONNECTIONS,
        cluster_bind: cluster,
        gossip_bind: gossip,
        cluster_advertise: cluster,
        gossip_advertise: gossip,
        seeds: vec![],
        placement_quorum: 1,
        retire_timeout: std::time::Duration::from_secs(3),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
        ..FabricSettings::standalone_default()
    };
    FabricHandle::boot(config, owner)
        .await
        .map_err(|error| format!("owner fabric boot: {error}"))
}
