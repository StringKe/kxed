use super::{AdmissionPhase, AdmissionStatus, MailboxRouter};
use kxed_runtime::fabric::{
    is_presence_control_kind, is_resident_kind, Envelope, InboundMode, Reject, KIND_PLUGIN_SESSION,
    KIND_TASK_EXECUTE,
};
use std::sync::atomic::Ordering;

impl MailboxRouter {
    /// Presence 控制帧、运维快照与 Resident kind 不随 Mailbox drain 关闭：前两者是集群状态读取与同步，后者的已激活实体服务到 Resident 自己的 drain，接管方的 release 也要在交接中得到回答。
    pub(super) fn closed_to(&self, kind: u16) -> bool {
        !self.open.load(Ordering::Acquire)
            && !is_presence_control_kind(kind)
            && !is_resident_kind(kind)
            && kind != kxed_runtime::fabric::KIND_NODE_STAT
    }

    /// drain 开始后新的远端 dispatch 与 Task 执行在 handler 之前以 Closed 拒绝：Closed 证明没有执行，发起方据此改投别的候选；gossip 通告到达之前的滞后选路也不会再落到本机。
    pub(super) fn intake_closed_to(&self, mode: InboundMode, kind: u16) -> bool {
        mode.is_remote()
            && mode.is_ask()
            && (kind == KIND_TASK_EXECUTE || kind > kxed_runtime::fabric::KIND_RESERVED)
            && !(self.work_intake)()
    }

    pub(super) fn admission_status(
        &self,
        mode: InboundMode,
        phase: AdmissionPhase,
        envelope: &Envelope,
    ) -> Result<AdmissionStatus, Reject> {
        if self.intake_closed_to(mode, envelope.kind) {
            return Err(Reject::Closed);
        }
        if self.closed_to(envelope.kind) {
            // Livecell 接入节点据 Closed 判定 owner 已停止收发、命令未执行，迁往存活节点重挂。
            return Err(if envelope.kind == KIND_PLUGIN_SESSION {
                Reject::Closed
            } else {
                Reject::Busy
            });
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
            && (envelope.kind == KIND_TASK_EXECUTE
                || envelope.kind > kxed_runtime::fabric::KIND_RESERVED)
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
