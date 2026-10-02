use bytes::Bytes;
use kxed_fabric::{Envelope, MailboxHandler, KIND_RESIDENT_RELEASE};
use kxed_resident::{
    decode_bounded, encode_bounded, ResidentId, ResidentReleaseFrame, ResidentReleaseOutcome,
    ResidentReleaseReply, WIRE_MAX_PAYLOAD,
};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

type AskFuture = Pin<Box<dyn Future<Output = Result<Bytes, kxed_fabric::AskHandlerError>> + Send>>;

/// 按脚本回复 `KIND_RESIDENT_RELEASE` 的假前任，不接 `ResidentPlugin`、不
/// 持有 slot：`ACTIVE_RESIDENT` 是进程级单例（kxed 的 `N>1` 是多进程不是
/// 多实例同进程），裸 `FabricHandle` 已经足以驱动 owner 侧的真实握手。
pub struct ScriptedPredecessor {
    scripts: Mutex<HashMap<String, Vec<ResidentReleaseOutcome>>>,
    /// 假前任回报的 fence 高水位；接管方必须发出比它更大的 fence。
    fence: u64,
}

impl ScriptedPredecessor {
    pub fn new(fence: u64) -> Self {
        Self {
            scripts: Mutex::new(HashMap::new()),
            fence,
        }
    }

    pub fn script(&self, id: &ResidentId, replies: Vec<ResidentReleaseOutcome>) {
        self.scripts
            .lock()
            .unwrap()
            .insert(id.as_str().to_string(), replies);
    }
}

impl MailboxHandler for ScriptedPredecessor {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, envelope: Envelope) -> AskFuture {
        let outcome = if envelope.kind == KIND_RESIDENT_RELEASE {
            match decode_bounded::<ResidentReleaseFrame>(&envelope.payload) {
                Ok(frame) => {
                    let mut scripts = self.scripts.lock().unwrap();
                    match scripts.get_mut(frame.id.as_str()) {
                        Some(remaining) if !remaining.is_empty() => remaining.remove(0),
                        _ => ResidentReleaseOutcome::Absent,
                    }
                }
                Err(_) => ResidentReleaseOutcome::Absent,
            }
        } else {
            ResidentReleaseOutcome::Absent
        };
        let reply = ResidentReleaseReply::new(outcome, self.fence);
        Box::pin(async move { Ok(encode_bounded(&reply, WIRE_MAX_PAYLOAD).expect("reply fits")) })
    }
}
