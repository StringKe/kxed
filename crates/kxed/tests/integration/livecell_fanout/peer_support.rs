#![cfg(feature = "livecell")]

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

/// 脚本化 peer：记录收到的 tell op 与载荷片段，NotificationAction ask 回预设 morph effect，载荷含 `overflow` 时回 ResourceLimit 失败。
pub(crate) struct ScriptedPeer {
    pub(crate) tells: Mutex<Vec<String>>,
    pub(crate) asks: Mutex<Vec<String>>,
}

impl ScriptedPeer {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            tells: Mutex::new(Vec::new()),
            asks: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn tell_ops(&self) -> Vec<String> {
        self.tells
            .lock()
            .unwrap()
            .iter()
            .map(|entry| entry.split(':').next().unwrap().to_string())
            .collect()
    }
}

impl kxed_runtime::fabric::MailboxHandler for ScriptedPeer {
    fn on_tell(&self, _env: kxed_runtime::fabric::Envelope) {}

    fn admit_parts(
        &self,
        _mode: kxed_runtime::fabric::InboundMode,
        _parts: &kxed_runtime::fabric::EnvelopeParts,
    ) -> Result<(), kxed_runtime::fabric::Reject> {
        Ok(())
    }

    // 默认实现对非空 metadata 一律返回 NoRoute；Relay/Notify 帧带 LcHeader，须显式放行。
    fn admit_envelope_parts(
        &self,
        _mode: kxed_runtime::fabric::InboundMode,
        _parts: &mut kxed_runtime::fabric::EnvelopeParts,
    ) -> Result<(), kxed_runtime::fabric::Reject> {
        Ok(())
    }

    fn route_tell_parts(
        &self,
        parts: kxed_runtime::fabric::EnvelopeParts,
    ) -> Result<(), kxed_runtime::fabric::Reject> {
        let header = String::from_utf8_lossy(parts.metadata()).into_owned();
        let op = if header.contains("\"NotificationAction\"") {
            "NotificationAction"
        } else if header.contains("\"Relay\"") {
            "Relay"
        } else {
            "Other"
        };
        let payload = String::from_utf8_lossy(parts.envelope().payload.as_ref());
        let snippet: String = payload.chars().take(80).collect();
        let kind = parts.envelope().kind;
        self.tells
            .lock()
            .unwrap()
            .push(format!("{op}:kind={kind}:{snippet}"));
        Ok(())
    }

    fn on_ask(
        &self,
        _env: kxed_runtime::fabric::Envelope,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<bytes::Bytes, kxed_runtime::fabric::AskHandlerError>> + Send,
        >,
    > {
        Box::pin(async { Err(kxed_runtime::fabric::AskHandlerError::TooLarge) })
    }

    fn on_ask_parts(
        &self,
        parts: kxed_runtime::fabric::EnvelopeParts,
    ) -> Pin<
        Box<
            dyn Future<
                    Output = Result<
                        kxed_runtime::fabric::ReplyParts,
                        kxed_runtime::fabric::AskHandlerError,
                    >,
                > + Send,
        >,
    > {
        let header = String::from_utf8_lossy(parts.metadata()).into_owned();
        let known = header
            .contains("\"NotificationAction\"")
            .then_some("notification_action");
        if let Some(op) = known {
            self.asks.lock().unwrap().push(op.to_string());
        }
        let overflow =
            String::from_utf8_lossy(parts.envelope().payload.as_ref()).contains("overflow");
        let (reply, body): (&'static [u8], &'static [u8]) = match known {
            Some(_) if overflow => (
                br#"{"Inline":{"http_status":413,"session":null}}"#,
                br#"{"error":"livecell html bytes exceeds the limit of 8192","failure":{"kind":"resource_limit","resource":"html bytes","limit":8192}}"#,
            ),
            Some(_) => (
                br#"{"Inline":{"http_status":200,"session":null}}"#,
                br#"{"kind":"morph","target":"livecell-notifications","html":"<div>from-owner</div>"}"#,
            ),
            None => (br#"{"Inline":{"http_status":200,"session":null}}"#, b"{}"),
        };
        Box::pin(async move {
            kxed_runtime::fabric::ReplyParts::segmented(
                bytes::Bytes::from_static(reply),
                bytes::Bytes::from_static(body),
            )
        })
    }
}
