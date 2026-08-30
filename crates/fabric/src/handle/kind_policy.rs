use super::*;

pub(super) fn required_capability(kind: u16) -> Option<NodeCapabilities> {
    match kind {
        KIND_JOB_STEAL | KIND_JOB_DELAY_SCHEDULE | KIND_JOB_DELAY_CANCEL | KIND_TASK_EXECUTE => {
            Some(NodeCapabilities::TASK_EXECUTION)
        }
        KIND_CRON_SEEN
        | KIND_TASK_CHILD_ADMIT
        | KIND_TASK_TIMER_HANDOFF
        | KIND_TASK_CRON_ADMIT
        | KIND_TASK_CRON_SEEN_HANDOFF => Some(NodeCapabilities::TASK_SCHEDULING),
        KIND_BROADCAST | KIND_CONNECTION_PUSH | KIND_BROADCAST_EVENT | KIND_CONNECTION_EVENT => {
            Some(NodeCapabilities::PUBLIC_CONNECTIONS)
        }
        _ => None,
    }
}

pub(super) fn capabilities_allow_kind(capabilities: NodeCapabilities, kind: u16) -> bool {
    required_capability(kind).is_none_or(|required| capabilities.contains(required))
}

pub(super) fn task_gate_for_kind(kind: u16) -> Option<TaskAdmissionGates> {
    match kind {
        KIND_TASK_ROOT_ADMIT
        | KIND_TASK_TIMER_HANDOFF
        | KIND_TASK_CRON_ADMIT
        | KIND_TASK_CRON_SEEN_HANDOFF => Some(TaskAdmissionGates::EXTERNAL_ROOT),
        KIND_TASK_CHILD_ADMIT | KIND_TASK_EXECUTE | KIND_TASK_SETTLE => {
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
        None => accepting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        KIND_RESERVED, KIND_TASK_CANCEL, KIND_TASK_CRON_CANCEL, KIND_TASK_CRON_LOOKUP,
        KIND_TASK_CRON_OCCURRENCES, KIND_TASK_RESULT, KIND_TASK_STATUS,
    };

    #[test]
    fn task_transport_kinds_have_exact_capability_policy() {
        assert_eq!(
            required_capability(KIND_TASK_EXECUTE),
            Some(NodeCapabilities::TASK_EXECUTION)
        );
        for kind in [
            KIND_TASK_CHILD_ADMIT,
            KIND_TASK_TIMER_HANDOFF,
            KIND_TASK_CRON_ADMIT,
            KIND_TASK_CRON_SEEN_HANDOFF,
        ] {
            assert_eq!(
                required_capability(kind),
                Some(NodeCapabilities::TASK_SCHEDULING)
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
}
