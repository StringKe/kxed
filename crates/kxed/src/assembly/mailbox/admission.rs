use super::{AdmissionPhase, AdmissionStatus, MailboxRouter};
use kxed_fabric::{
    is_presence_control_kind, is_resident_kind, Envelope, InboundMode, Reject, KIND_TASK_EXECUTE,
};
use std::sync::atomic::Ordering;

impl MailboxRouter {
    /// Presence 控制帧与 Resident kind 不随 Mailbox drain 关闭：前者是集群状态同步，
    /// 后者的已激活实体服务到 Resident 自己的 drain，接管方的 release 也要在交接中得到回答。
    pub(super) fn closed_to(&self, kind: u16) -> bool {
        !self.open.load(Ordering::Acquire)
            && !is_presence_control_kind(kind)
            && !is_resident_kind(kind)
    }

    pub(super) fn admission_status(
        &self,
        mode: InboundMode,
        phase: AdmissionPhase,
        envelope: &Envelope,
    ) -> Result<AdmissionStatus, Reject> {
        if self.closed_to(envelope.kind) {
            return Err(Reject::Busy);
        }
        let admission = if mode.is_ask() {
            self.ask
                .get(&envelope.kind)
                .map(|route| route.admission.as_ref())
        } else {
            self.tell
                .get(&envelope.kind)
                .map(|route| route.admission.as_ref())
        }
        .ok_or(Reject::NoRoute)?;
        if !self.task_eligible
            && (envelope.kind == KIND_TASK_EXECUTE || envelope.kind > kxed_fabric::KIND_RESERVED)
        {
            if mode.is_remote() {
                self.remote_task_rejects.record(Reject::Busy);
            }
            return Err(Reject::Busy);
        }
        match admission {
            Some(admission) => admission(mode, phase, envelope),
            None => Ok(AdmissionStatus::Queued),
        }
    }
}
