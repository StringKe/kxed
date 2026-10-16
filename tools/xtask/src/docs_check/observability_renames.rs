//! 指标结局后缀、标签与告警按 `docs/NAMING.md` 第 7 节词表改名的一轮，与 `renames::RENAMES` 同样并入
//! `removed_names` 与 `upgrading_links` 的名单；标签改名按「指标名{旧标签」登记，`{a,b}` 列表写法另登一条。

use super::code_renames::CODE_RENAMES;
use super::metric_renames::METRIC_RENAMES;
use super::renames::RENAMES;

type Rename = (&'static str, &'static str, &'static str);

/// `RENAMES`、`METRIC_RENAMES`、`CODE_RENAMES` 与本轮登记的全部改名。
pub(super) fn all_renames() -> impl Iterator<Item = &'static Rename> {
    RENAMES
        .iter()
        .chain(METRIC_RENAMES)
        .chain(CODE_RENAMES)
        .chain(OBSERVABILITY_RENAMES)
}

/// （已删除的名字, 现行写法, 现行小节）。
#[rustfmt::skip]
const OBSERVABILITY_RENAMES: &[Rename] = &[
    ("kxed_auth_login_limit_saturated_total", "kxed_auth_login_limit_saturation_total", "observability-vocabulary"),
    ("kxed_fly_login_limit_saturated_total", "kxed_fly_login_limit_saturation_total", "observability-vocabulary"),
    ("kxed_auth_store_pool_exhausted_total", "kxed_auth_store_pool_exhaustion_total", "observability-vocabulary"),
    ("kxed_database_pool_exhausted_total", "kxed_database_pool_exhaustion_total", "observability-vocabulary"),
    ("kxed_database_release_closed_total", "kxed_database_release_close_total", "observability-vocabulary"),
    ("kxed_event_durable_skipped_total", "kxed_event_durable_skip_total", "observability-vocabulary"),
    ("kxed_fabric_ask_cancel_sent_total", "kxed_fabric_ask_cancel_send_total", "observability-vocabulary"),
    ("kxed_fabric_ask_cancel_received_total", "kxed_fabric_ask_cancel_receive_total", "observability-vocabulary"),
    ("kxed_fabric_ask_cancel_tombstone_evicted_total", "kxed_fabric_ask_cancel_tombstone_evict_total", "observability-vocabulary"),
    ("kxed_fabric_gossip_accepted_total", "kxed_fabric_gossip_accept_total", "observability-vocabulary"),
    ("kxed_fabric_psk_accepted_total", "kxed_fabric_psk_accept_total", "observability-vocabulary"),
    ("kxed_fabric_session_closed_total", "kxed_fabric_session_close_total", "observability-vocabulary"),
    ("kxed_fabric_silent_session_reaped_total", "kxed_fabric_silent_session_reap_total", "observability-vocabulary"),
    ("kxed_fabric_user_convergence_suppressed_total", "kxed_fabric_user_convergence_suppression_total", "observability-vocabulary"),
    ("kxed_http_linger_skipped_total", "kxed_http_linger_skip_total", "observability-vocabulary"),
    ("kxed_http_requests_abandoned_total", "kxed_http_request_abandon_total", "observability-vocabulary"),
    ("kxed_livecell_session_push_lagged_total", "kxed_livecell_session_push_lag_total", "observability-vocabulary"),
    ("kxed_placement_lease_expired_total", "kxed_placement_lease_expire_total", "observability-vocabulary"),
    ("kxed_placement_left_at_evicted_total", "kxed_placement_left_at_evict_total", "observability-vocabulary"),
    ("kxed_resident_call_abandoned_total", "kxed_resident_call_abandon_total", "observability-vocabulary"),
    ("kxed_resident_call_retried_total", "kxed_resident_call_retry_total", "observability-vocabulary"),
    ("kxed_resident_deactivate_forced_total", "kxed_resident_deactivate_force_total", "observability-vocabulary"),
    ("kxed_resident_notify_forwarded_total", "kxed_resident_notify_forward_total", "observability-vocabulary"),
    ("kxed_resident_superseded_total", "kxed_resident_supersede_total", "observability-vocabulary"),
    ("kxed_search_sync_rebuilds_abandoned_total", "kxed_search_sync_rebuild_abandon_total", "observability-vocabulary"),
    ("kxed_security_forwarded_header_ignored_total", "kxed_security_forwarded_header_ignore_total", "observability-vocabulary"),
    ("kxed_session_anonymous_evicted_total", "kxed_session_anonymous_evict_total", "observability-vocabulary"),
    ("kxed_session_evicted_total", "kxed_session_evict_total", "observability-vocabulary"),
    ("kxed_task_cron_reconcile_retired_total", "kxed_task_cron_reconcile_retire_total", "observability-vocabulary"),
    ("kxed_task_cron_tombstone_evicted_total", "kxed_task_cron_tombstone_evict_total", "observability-vocabulary"),
    ("kxed_task_settlement_ignored_total", "kxed_task_settlement_ignore_total", "observability-vocabulary"),
    ("kxed_task_started_total", "kxed_task_start_total", "observability-vocabulary"),
    ("kxed_connection_stall_eviction_total", "kxed_connection_stall_evict_total", "observability-vocabulary"),
    ("kxed_task_unexplained_total", "kxed_task_unexplained_records_total", "observability-vocabulary"),
    ("kxed_task_terminal_total{status", "kxed_task_terminal_total{state", "observability-vocabulary"),
    ("kxed_task_terminal_total{mode,status", "kxed_task_terminal_total{mode,state", "observability-vocabulary"),
    ("kxed_task_duration_seconds{mode,status", "kxed_task_duration_seconds{mode,state", "observability-vocabulary"),
    ("kxed_task_panic_total{stage", "kxed_task_panic_total{phase", "observability-vocabulary"),
    ("kxed_fabric_tell_ok_total{dest", "kxed_fabric_tell_ok_total{target", "observability-vocabulary"),
    ("kxed_fabric_tell_busy_total{dest", "kxed_fabric_tell_busy_total{target", "observability-vocabulary"),
    ("kxed_auth_unavailable_total{cause", "kxed_auth_unavailable_total{reason", "observability-vocabulary"),
    ("kxed_auth_store_timeout_total{guard,path", "kxed_auth_store_timeout_total{guard,source", "observability-vocabulary"),
    ("kxed_plugin_ready{plugin", "kxed_plugin_ready{name", "observability-vocabulary"),
    ("kxed_plugin_failure_total{plugin", "kxed_plugin_failure_total{name", "observability-vocabulary"),
    ("kxed_tls_handshake_failure_total{listener", "kxed_tls_handshake_failure_total{protocol", "observability-vocabulary"),
    ("kxed_connection_write_timeout_total{lifecycle", "kxed_connection_write_timeout_total{phase", "observability-vocabulary"),
    ("kxed_connection_write_timeout_total{protocol,lifecycle", "kxed_connection_write_timeout_total{protocol,phase", "observability-vocabulary"),
    ("kxed_presence_peer_decode_reject_total{kind", "kxed_presence_peer_decode_reject_total{operation", "observability-vocabulary"),
    ("kxed_livecell_replay_bytes{ring", "kxed_livecell_replay_bytes{name", "observability-vocabulary"),
    ("kxed_database_query_duration_seconds{kind", "kxed_database_query_duration_seconds{operation", "observability-vocabulary"),
    ("KxedTaskStorageSlow", "KxedTaskStorageLatencyHigh", "observability-vocabulary"),
    ("KxedFabricUserConvergenceFanout", "KxedFabricUserConvergenceFanoutRatioHigh", "observability-vocabulary"),
    ("KxedRuntimePanic", "KxedRuntimePanicked", "observability-vocabulary"),
    ("KxedLivecellForwardFailureHigh", "KxedLivecellForwardFailing", "observability-vocabulary"),
    ("KxedFabricForeignSettle", "KxedFabricForeignSettled", "observability-vocabulary"),
    ("KxedPlacementSilentPeers", "KxedPlacementPeerSilent", "observability-vocabulary"),
    ("KxedPlacementFenceSkew", "KxedPlacementFenceSkewed", "observability-vocabulary"),
    ("KxedPlacementClaimBackpressure", "KxedPlacementClaimBackpressureRatioHigh", "observability-vocabulary"),
    ("KxedHttpRequestsAbandoned", "KxedHttpRequestAbandonRatioHigh", "observability-vocabulary"),
    ("KxedFabricHelloVersionMismatch", "KxedFabricHelloVersionMismatched", "observability-vocabulary"),
    ("KxedBuildSkew", "KxedBuildRevisionMismatch", "observability-vocabulary"),
    ("KxedTaskResultUnreadable", "KxedTaskUnexplainedSettled", "observability-vocabulary"),
    ("KxedTaskForeignEnvelopeFormat", "KxedTaskForeignFormatReleased", "observability-vocabulary"),
    ("KxedTaskStorageClockJump", "KxedTaskStorageClockJumped", "observability-vocabulary"),
    ("KxedAdmissionSaturated", "KxedHttpAdmissionSaturated", "observability-vocabulary"),
    ("KxedDatabasePoolExhausted", "KxedDatabasePoolSaturated", "observability-vocabulary"),
    ("KxedDatabaseSlowQueries", "KxedDatabaseQueryLatencyHigh", "observability-vocabulary"),
    ("KxedLivecellRejecting", "KxedLivecellAdmissionSaturated", "observability-vocabulary"),
    ("KxedTaskUnregisteredNameRecords", "KxedTaskUnregisteredNameStuck", "observability-vocabulary"),
    ("KxedHttpSseDropped", "KxedHttpSseDropSustained", "observability-vocabulary"),
    ("KxedSearchSyncStatusStale", "KxedSearchSyncStatusStalled", "observability-vocabulary"),
];
