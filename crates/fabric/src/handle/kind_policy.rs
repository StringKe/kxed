use crate::types::{
    is_presence_control_kind, is_task_transport_kind, ProcessCapabilities, KIND_BROADCAST,
    KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT, KIND_CONNECTION_PUSH, KIND_CRON_SEEN,
    KIND_JOB_DELAY_CANCEL, KIND_JOB_DELAY_SCHEDULE, KIND_JOB_STEAL, KIND_NODE_STAT,
    KIND_PLACEMENT_VIEW, KIND_PLUGIN_SESSION, KIND_RESIDENT_CALL, KIND_RESIDENT_NOTIFY,
    KIND_RESIDENT_RELEASE, KIND_TASK_CHILD_ADMIT, KIND_TASK_CRON_ADMIT,
    KIND_TASK_CRON_SEEN_HANDOFF, KIND_TASK_EXECUTE, KIND_TASK_ROOT_ADMIT, KIND_TASK_SETTLE,
    KIND_TASK_TIMER_HANDOFF,
};
use crate::TaskAdmissionGates;

pub(super) fn required_capability(kind: u16) -> Option<ProcessCapabilities> {
    match kind {
        KIND_JOB_STEAL
        | KIND_JOB_DELAY_SCHEDULE
        | KIND_JOB_DELAY_CANCEL
        | KIND_TASK_EXECUTE
        | KIND_RESIDENT_CALL
        | KIND_RESIDENT_NOTIFY
        | KIND_RESIDENT_RELEASE => Some(ProcessCapabilities::TASK_EXECUTION),
        KIND_CRON_SEEN
        | KIND_TASK_CHILD_ADMIT
        | KIND_TASK_TIMER_HANDOFF
        | KIND_TASK_CRON_ADMIT
        | KIND_TASK_CRON_SEEN_HANDOFF => Some(ProcessCapabilities::TASK_SCHEDULING),
        KIND_BROADCAST
        | KIND_CONNECTION_PUSH
        | KIND_BROADCAST_EVENT
        | KIND_CONNECTION_EVENT
        | KIND_PLUGIN_SESSION => Some(ProcessCapabilities::PUBLIC_CONNECTIONS),
        _ => None,
    }
}

pub(super) fn capabilities_allow_kind(capabilities: ProcessCapabilities, kind: u16) -> bool {
    required_capability(kind).is_none_or(|required| capabilities.contains(required))
}

pub(super) fn task_gate_for_kind(kind: u16) -> Option<TaskAdmissionGates> {
    match kind {
        KIND_TASK_ROOT_ADMIT
        | KIND_TASK_TIMER_HANDOFF
        | KIND_TASK_CRON_ADMIT
        | KIND_TASK_CRON_SEEN_HANDOFF => Some(TaskAdmissionGates::EXTERNAL_ROOT),
        KIND_TASK_CHILD_ADMIT | KIND_TASK_EXECUTE | KIND_TASK_SETTLE | KIND_RESIDENT_RELEASE => {
            Some(TaskAdmissionGates::INTERNAL_WORK)
        }
        _ => None,
    }
}

pub(super) fn kind_is_accepted(accepting: bool, gates: TaskAdmissionGates, kind: u16) -> bool {
    match task_gate_for_kind(kind) {
        Some(TaskAdmissionGates::EXTERNAL_ROOT) => {
            accepting && gates.contains(TaskAdmissionGates::EXTERNAL_ROOT)
        }
        Some(TaskAdmissionGates::INTERNAL_WORK) => {
            gates.contains(TaskAdmissionGates::INTERNAL_WORK)
        }
        Some(_) => false,
        None if is_task_transport_kind(kind) => true,
        // drain 期间仍服务既有会话，只拒新建；不挂 INTERNAL_WORK，
        // 否则会话面的可用性会变成 Task 准入策略的函数。
        None if kind == KIND_PLUGIN_SESSION => true,
        // 放置探针在 drain 期间也必须回答，否则对端会因为收不到本机指纹
        // 把本机踢出 agreement，退出中的进程反过来把整个集群推进 degraded。
        None if kind == KIND_PLACEMENT_VIEW => true,
        // 运维快照只读进程内计数，退出中的进程也要能被统计到。
        None if kind == KIND_NODE_STAT => true,
        None if is_presence_control_kind(kind) => true,
        None => accepting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        KIND_EVENT, KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC, KIND_RESERVED,
        KIND_TASK_CANCEL, KIND_TASK_CRON_CANCEL, KIND_TASK_CRON_LOOKUP, KIND_TASK_CRON_OCCURRENCES,
        KIND_TASK_RESULT, KIND_TASK_STATUS,
    };

    #[test]
    fn task_transport_kinds_have_exact_capability_policy() {
        assert_eq!(
            required_capability(KIND_TASK_EXECUTE),
            Some(ProcessCapabilities::TASK_EXECUTION)
        );
        for kind in [
            KIND_TASK_CHILD_ADMIT,
            KIND_TASK_TIMER_HANDOFF,
            KIND_TASK_CRON_ADMIT,
            KIND_TASK_CRON_SEEN_HANDOFF,
        ] {
            assert_eq!(
                required_capability(kind),
                Some(ProcessCapabilities::TASK_SCHEDULING)
            );
        }
        for kind in [
            KIND_TASK_ROOT_ADMIT,
            KIND_TASK_SETTLE,
            KIND_TASK_CANCEL,
            KIND_TASK_STATUS,
            KIND_TASK_RESULT,
            KIND_TASK_CRON_CANCEL,
            KIND_TASK_CRON_LOOKUP,
            KIND_TASK_CRON_OCCURRENCES,
            KIND_NODE_STAT,
            KIND_RESERVED + 1,
            u16::MAX,
        ] {
            assert_eq!(required_capability(kind), None);
        }
    }

    #[test]
    fn task_transport_kinds_have_exact_dynamic_gate_policy() {
        for kind in [
            KIND_TASK_ROOT_ADMIT,
            KIND_TASK_TIMER_HANDOFF,
            KIND_TASK_CRON_ADMIT,
            KIND_TASK_CRON_SEEN_HANDOFF,
        ] {
            assert_eq!(
                task_gate_for_kind(kind),
                Some(TaskAdmissionGates::EXTERNAL_ROOT)
            );
        }
        for kind in [KIND_TASK_CHILD_ADMIT, KIND_TASK_EXECUTE, KIND_TASK_SETTLE] {
            assert_eq!(
                task_gate_for_kind(kind),
                Some(TaskAdmissionGates::INTERNAL_WORK)
            );
        }
        for kind in [
            KIND_TASK_CANCEL,
            KIND_TASK_STATUS,
            KIND_TASK_RESULT,
            KIND_TASK_CRON_CANCEL,
            KIND_TASK_CRON_LOOKUP,
            KIND_TASK_CRON_OCCURRENCES,
        ] {
            assert_eq!(task_gate_for_kind(kind), None);
            assert!(kind_is_accepted(false, TaskAdmissionGates::CLOSED, kind));
        }
    }

    #[test]
    fn resident_and_plugin_session_kinds_have_exact_capability_policy() {
        for kind in [
            KIND_RESIDENT_CALL,
            KIND_RESIDENT_NOTIFY,
            KIND_RESIDENT_RELEASE,
        ] {
            assert_eq!(
                required_capability(kind),
                Some(ProcessCapabilities::TASK_EXECUTION)
            );
        }
        assert_eq!(
            required_capability(KIND_PLUGIN_SESSION),
            Some(ProcessCapabilities::PUBLIC_CONNECTIONS)
        );
    }

    #[test]
    fn resident_release_gates_on_internal_work_while_call_and_notify_stay_ungated() {
        assert_eq!(
            task_gate_for_kind(KIND_RESIDENT_RELEASE),
            Some(TaskAdmissionGates::INTERNAL_WORK)
        );
        assert!(kind_is_accepted(
            false,
            TaskAdmissionGates::INTERNAL_WORK,
            KIND_RESIDENT_RELEASE
        ));
        assert!(!kind_is_accepted(
            false,
            TaskAdmissionGates::CLOSED,
            KIND_RESIDENT_RELEASE
        ));
        for kind in [KIND_RESIDENT_CALL, KIND_RESIDENT_NOTIFY] {
            assert_eq!(task_gate_for_kind(kind), None);
            assert!(kind_is_accepted(true, TaskAdmissionGates::CLOSED, kind));
            assert!(!kind_is_accepted(false, TaskAdmissionGates::CLOSED, kind));
        }
    }

    #[test]
    fn plugin_session_kind_stays_accepted_during_drain_without_internal_work_gate() {
        assert_eq!(task_gate_for_kind(KIND_PLUGIN_SESSION), None);
        assert!(kind_is_accepted(
            false,
            TaskAdmissionGates::CLOSED,
            KIND_PLUGIN_SESSION
        ));
        assert!(kind_is_accepted(
            true,
            TaskAdmissionGates::OPEN,
            KIND_PLUGIN_SESSION
        ));
    }

    #[test]
    fn node_stat_kind_stays_accepted_while_admission_is_closed() {
        assert_eq!(required_capability(KIND_NODE_STAT), None);
        assert_eq!(task_gate_for_kind(KIND_NODE_STAT), None);
        assert!(kind_is_accepted(
            false,
            TaskAdmissionGates::CLOSED,
            KIND_NODE_STAT
        ));
    }

    #[test]
    fn presence_control_kinds_stay_accepted_while_admission_is_closed() {
        for kind in [KIND_PRESENCE_PUT, KIND_PRESENCE_EVICT, KIND_PRESENCE_SYNC] {
            assert_eq!(required_capability(kind), None);
            assert_eq!(task_gate_for_kind(kind), None);
            assert!(kind_is_accepted(false, TaskAdmissionGates::CLOSED, kind));
        }
        assert!(!kind_is_accepted(
            false,
            TaskAdmissionGates::CLOSED,
            KIND_EVENT
        ));
    }
}
