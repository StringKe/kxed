//! 每个 `kxed_resident_*` 与 `kxed_placement_*` family 的 `# HELP` 文本，渲染函数按名字取用，新增 family 漏写时由 `every_rendered_family_has_help` 测试发现。

use std::fmt::Write as _;

/// 写出 `# HELP` 与 `# TYPE` 两行。
pub(crate) fn write_header(output: &mut String, name: &str, kind: &str) {
    let _ = writeln!(output, "# HELP {name} {}", help(name));
    let _ = writeln!(output, "# TYPE {name} {kind}");
}

fn help(name: &str) -> &'static str {
    match name {
        "kxed_resident_instances" => "Resident instances currently active in this process.",
        "kxed_resident_instance_limit" => {
            "Configured limit of active Resident instances in this process."
        }
        "kxed_resident_mailbox_depth" => {
            "Messages queued in Resident mailboxes and not yet taken by an actor."
        }
        "kxed_resident_mailbox_bytes" => {
            "Mailbox byte budget held by queued and in-progress Resident messages."
        }
        "kxed_resident_activate_total" => "Resident activate callbacks by outcome.",
        "kxed_resident_activate_reject_total" => {
            "Cold Resident activations rejected before activate ran, by reason."
        }
        "kxed_resident_deactivate_total" => "Resident deactivations by reason.",
        "kxed_resident_deactivate_force_total" => {
            "Resident deactivate callbacks aborted after deactivate_timeout."
        }
        "kxed_resident_deactivate_panic_total" => "Resident deactivate callbacks that panicked.",
        "kxed_resident_call_total" => "Resident calls finished on the caller side, by outcome.",
        "kxed_resident_handle_total" => {
            "Resident handler runs on the owner, by source and outcome."
        }
        "kxed_resident_mailbox_reject_total" => "Messages a Resident mailbox refused, by reason.",
        "kxed_resident_mailbox_drop_total" => {
            "Queued Resident notifies dropped because the activation ended or lost ownership."
        }
        "kxed_resident_notify_forward_total" => "Resident notifies forwarded to the current owner.",
        "kxed_resident_notify_drop_total" => {
            "Resident notifies dropped on the receiving side, by reason."
        }
        "kxed_resident_supersede_total" => {
            "Resident activations superseded through ResidentCtx::supersede."
        }
        "kxed_resident_redirect_total" => {
            "Resident calls routed again after the placement view changed."
        }
        "kxed_resident_release_total" => {
            "Resident release handshakes answered by this process, by outcome."
        }
        "kxed_resident_call_from_event_total" => {
            "Resident calls and notifies issued from an #[on(E, every_process)] subscriber, or from a default #[on(E)] subscriber of an event emitted there."
        }
        "kxed_resident_call_retry_total" => {
            "Framework retries of Resident calls after Unavailable or Busy."
        }
        "kxed_resident_call_abandon_total" => {
            "Resident calls dequeued after the caller stopped waiting."
        }
        "kxed_resident_tick_total" => "Resident tick callbacks run.",
        "kxed_resident_tick_error_total" => {
            "Resident tick callbacks that returned an error or panicked."
        }
        "kxed_resident_tick_in_flight" => "Resident tick callbacks currently running.",
        "kxed_resident_tick_seconds_total" => "Total seconds spent in Resident tick callbacks.",
        "kxed_resident_activate_in_flight" => "Resident activate callbacks currently running.",
        "kxed_resident_activate_seconds_total" => {
            "Total seconds spent in Resident activate callbacks."
        }
        "kxed_resident_handle_in_flight" => "Resident handlers currently running, by source.",
        "kxed_resident_handle_seconds_total" => {
            "Total seconds spent in Resident handlers, by source."
        }
        "kxed_resident_deactivate_in_flight" => "Resident deactivate callbacks currently running.",
        "kxed_resident_deactivate_seconds_total" => {
            "Total seconds spent in Resident deactivate callbacks."
        }
        "kxed_placement_epoch" => "Membership epoch of the current Resident placement view.",
        "kxed_placement_candidates" => {
            "Processes eligible to host Residents in the current placement view."
        }
        "kxed_placement_degraded" => "1 when the Resident placement view is degraded.",
        "kxed_placement_degraded_reason" => {
            "1 for the reason the Resident placement view is degraded."
        }
        "kxed_placement_quorum_agreeing_members" => {
            "Members that agree with the local placement view."
        }
        "kxed_placement_quorum_size" => {
            "Members required to agree before placement is not degraded."
        }
        "kxed_placement_lease_expire_total" => {
            "Placement decisions refused while the local lease was expired."
        }
        "kxed_placement_lease_teardown_total" => "Full teardowns after an expired lease recovered.",
        "kxed_placement_clock_stall_total" => {
            "Placement leases revoked because the peers' clocks showed the local monotonic clock had stalled."
        }
        "kxed_placement_left_at_evict_total" => {
            "Departed predecessors evicted from the takeover window."
        }
        "kxed_placement_fence_skew_total" => {
            "Times the local wall clock was behind a known fence second."
        }
        "kxed_placement_fence_skew_max_seconds" => {
            "Largest observed lag of the local wall clock behind a fence second."
        }
        "kxed_placement_primed" => "1 once this process computed its first placement view.",
        "kxed_placement_takeover_settled" => {
            "1 when the takeover gate no longer holds cold activations for this process's readiness, lease start or a departure-record overflow."
        }
        "kxed_placement_unstable_identity" => {
            "1 when a clustered process runs without an explicit fabric.node_id and fabric.generation."
        }
        "kxed_placement_claim_total" => "Resident takeover claims by outcome.",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use crate::resident::metrics::ResidentMetrics;
    use crate::resident::placement::PlacementMetrics;

    #[test]
    fn every_rendered_family_has_help() {
        let rendered =
            ResidentMetrics::default().render(0, 0, 0, 0) + &PlacementMetrics::default().render();
        let families: Vec<&str> = rendered
            .lines()
            .filter_map(|line| line.strip_prefix("# TYPE "))
            .filter_map(|line| line.split(' ').next())
            .collect();
        assert!(families.len() > 40, "{families:?}");
        for family in families {
            let header = format!("# HELP {family} ");
            let help = rendered
                .lines()
                .find_map(|line| line.strip_prefix(header.as_str()))
                .unwrap_or_default();
            assert!(!help.is_empty(), "{family} has no HELP text");
        }
    }
}
