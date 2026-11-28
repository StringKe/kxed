//! SQL 与 Redis 两个存储 target 共用的 backend 中立合同用例、场景与辅助代码；两个 target 各用一行 `#[path]` 引入本目录。

use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    CronAdmission, CronAdvance, CronOccurrenceQuery, GraphChildAdmission, GraphChildrenQuery,
    GraphDefinition, GraphMapCheckpoint, StoredCronSchedule, StoredTaskType, TaskAdmission,
    TaskClaim, TaskLease, TaskStore,
};
use kxed_runtime::task::{ChildKey, TaskId, TaskMode};
use std::sync::Arc;
use std::time::Duration;

pub mod admission;
pub mod batch;
pub mod checkpoint;
pub mod clock_skew;
pub mod control;
pub mod cron;
pub mod cron_catalog_alias;
pub mod cron_catalog_scenario;
pub mod cron_model;
pub mod cron_policy;
#[cfg(unix)]
pub mod cron_process_scenario;
pub mod dead_letter;
pub mod dead_letter_round;
pub mod exclusive;
pub mod followers;
pub mod graph;
pub mod graph_service_support;
pub mod limits;
pub mod names;
pub mod pause_scenario;
pub mod pending;
pub mod priority;
pub mod retention;
pub mod service_support;
pub mod snooze;
pub mod submit_all;
pub mod unfinished;
pub mod unique;

/// 同一命名空间的两个独立连接；第二个连接证明状态经存储可见，而不是停留在某个连接的进程内状态。
pub type Store = Arc<dyn TaskStore>;

/// 为一个后端生成全部接纳、检查点、Cron 与 Graph 合同用例；`$run` 打开两个连接、执行用例并清理后端。
macro_rules! contract_cases {
    (@each $attrs:tt $run:path; $($module:ident :: $case:ident),* $(,)?) => {
        $($crate::storage_contract::contract_cases!(@case $attrs $run, $module, $case);)*
    };
    (@case [$(#[$attr:meta])*] $run:path, $module:ident, $case:ident) => {
        #[tokio::test]
        $(#[$attr])*
        async fn $case() {
            $run($crate::storage_contract::$module::$case).await;
        }
    };
    ($(#[$attr:meta])* $run:path) => {
        $crate::storage_contract::contract_cases!(@each [$(#[$attr])*] $run;
            admission::immediate_admission_is_claimable_under_a_lagging_store_clock,
            admission::immediate_admission_keeps_its_due_under_a_leading_store_clock,
            admission::the_trace_context_survives_admission_and_claim,
            admission::name_census_counts_unfinished_records_per_declaration,
            admission::status_census_counts_unfinished_records_per_status,
            admission::status_census_counts_due_scheduled_records,
            admission::foreign_format_records_list_unfinished_records_by_first_byte,
            checkpoint::a_late_checkpoint_cannot_roll_back_the_attempt_within_its_lease,
            checkpoint::a_late_begin_cannot_overwrite_an_interrupt_of_the_same_attempt,
            checkpoint::unexplained_claims_count_only_under_a_live_lease,
            checkpoint::a_progress_checkpoint_grows_the_input_for_the_next_owner,
            snooze::a_snoozed_record_waits_for_its_due_and_keeps_its_keys,
            clock_skew::a_due_skew_moves_only_the_due_comparison,
            cron::registration_is_idempotent_and_keeps_the_cursor,
            cron::advance_commits_exactly_one_occurrence_and_task,
            cron::advance_waits_for_the_store_clock,
            cron::advance_rejects_an_occupied_task_id_without_writing,
            cron::cancel_fences_the_old_incarnation_and_keeps_its_history,
            cron::replace_is_conditioned_on_the_cursor,
            cron::rebuilding_a_cancelled_schedule_replaces_its_template,
            cron::scan_skips_excluded_incarnations_without_shrinking_the_page,
            cron::occurrence_pages_follow_the_scheduled_cursor,
            cron_policy::a_skipping_advance_moves_only_the_cursor,
            cron_policy::the_latest_occurrence_is_the_most_recently_scheduled,
            graph::children_replay_and_seal_rules,
            graph::map_reduce_phases_survive_reconnection,
            graph::a_replaced_root_owner_is_fenced,
            graph::a_released_root_is_queued_and_reopens_in_its_phase,
            graph::child_pages_are_contiguous,
            graph::cancelling_the_root_revokes_unfinished_children,
            retention::an_expired_record_stays_distinguishable_from_absent_until_the_grace_ends,
            retention::a_reused_idempotency_key_keeps_the_expired_record_until_the_grace_ends,
            retention::a_record_crossing_its_retention_never_reads_as_absent,
            retention::a_visible_record_never_reads_as_absent_under_concurrent_readers,
            dead_letter::dead_letters_page_by_death_time_and_filter_by_name,
            dead_letter::requeue_replaces_the_dead_letter_atomically_and_inherits_its_key,
            dead_letter::purged_and_expired_dead_letters_leave_the_list_and_reach_prune,
            priority::higher_priority_is_claimed_first_and_survives_reconnection,
            priority::a_future_high_priority_task_does_not_block_due_low_priority_work,
            priority::priority_orders_claims_across_declarations,
            exclusive::one_exclusive_key_is_held_by_one_task_at_a_time,
            exclusive::releasing_the_holder_frees_its_exclusive_key,
            exclusive::a_skip_task_is_handed_back_while_its_key_is_held,
            exclusive::an_exclusive_key_follows_the_lease_of_its_holder,
            followers::followers_are_admitted_with_the_winning_settlement,
            followers::a_lost_settlement_admits_no_followers,
            control::control_rows_are_shared_overwritten_and_deleted,
            control::an_expiring_control_row_ends_on_the_store_clock,
            control::invalid_control_rows_are_rejected,
            unique::a_unique_key_admits_one_unfinished_task,
            unique::an_until_started_key_frees_once_the_holder_runs,
            unique::concurrent_duplicates_converge_on_one_record,
            unique::a_unique_window_ends_on_the_store_clock,
            unique::replace_cancels_a_pending_holder_and_takes_the_key,
            unique::replace_never_touches_a_running_holder,
            unique::concurrent_replacements_leave_one_pending_record,
            unique::replace_closes_the_children_of_a_released_graph_root,
            limits::global_concurrency_caps_running_tasks_across_connections,
            limits::concurrent_claims_never_exceed_the_global_concurrency,
            limits::a_global_slot_follows_the_lease_of_its_holder,
            limits::a_rate_window_caps_starts_across_connections,
            limits::a_rate_window_moves_on_with_the_store_clock,
            limits::a_limited_claim_without_due_work_takes_no_slot,
            batch::batch_progress_counts_children_by_outcome,
            pending::cancel_pending_leaves_running_roots_and_graph_children_alone,
            pending::cancel_pending_pages_and_closes_a_queued_graph_root,
            unfinished::unfinished_named_lists_unfinished_records_with_their_input,
            submit_all::submit_all_admits_every_record_in_one_write,
            submit_all::submit_all_leaves_nothing_when_one_record_conflicts,
            submit_all::submit_all_converges_keyed_records_on_their_first_admission,
            submit_all::submit_all_leaves_nothing_when_a_key_was_used_for_other_input,
            submit_all::submit_all_stores_the_unique_window_of_each_record,
            submit_all::submit_all_replaces_pending_holders_in_batch_order,
        );
    };
}
pub(crate) use contract_cases;

pub fn declaration() -> StoredTaskType {
    StoredTaskType {
        kind: 400,
        name: "store_contract".into(),
        version: 1,
    }
}

pub fn admission() -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: declaration(),
        input: Bytes::from_static(b"contract-input"),
        due_unix_ms: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"contract-input").as_bytes(),
        actor: Actor::system(),
        priority: kxed_runtime::task::TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    }
}

/// 合同不涉及租约到期，租期取得足够长，共享后端上的并行负载不会让 root 在用例中途失去租约。
pub fn claim(owner: u8) -> TaskClaim {
    TaskClaim {
        owner: [owner; 16],
        declarations: vec![declaration()],
        limit: 64,
        lease_for: Duration::from_secs(300),
        limits: Vec::new(),
    }
}

pub const RETENTION: Duration = Duration::from_secs(60);

pub fn schedule(first_due_unix_ms: i64) -> CronAdmission {
    CronAdmission {
        id: uuid::Uuid::new_v4().simple().to_string().parse().unwrap(),
        task_type: declaration(),
        input: Bytes::from_static(b"cron-template"),
        fingerprint: *blake3::hash(b"cron-template").as_bytes(),
        first_due_unix_ms,
        actor: Actor::system(),
    }
}

pub fn template(existing: &CronAdmission, input: &'static [u8]) -> CronAdmission {
    CronAdmission {
        input: Bytes::from_static(input),
        fingerprint: *blake3::hash(input).as_bytes(),
        ..existing.clone()
    }
}

pub fn advance(record: &StoredCronSchedule, next: Option<i64>) -> CronAdvance {
    CronAdvance {
        id: record.admission.id,
        incarnation: record.incarnation,
        scheduled_unix_ms: record.next_due_unix_ms.unwrap(),
        next_due_unix_ms: next,
        task: admission(),
        retention: RETENTION,
        admit: true,
    }
}

pub fn occurrences(record: &StoredCronSchedule) -> CronOccurrenceQuery {
    CronOccurrenceQuery {
        id: record.admission.id,
        incarnation: record.incarnation,
        after: None,
        limit: 32,
    }
}

pub fn definition(mode: TaskMode) -> GraphDefinition {
    let mut child_type = declaration();
    child_type.kind += 1;
    child_type.name = "store_contract_child".into();
    GraphDefinition {
        mode,
        child_type,
        child_result_bytes: 1024,
        max_children: 16,
        max_bytes: 1_048_576,
        max_in_flight: 2,
        reorder_window: 2,
        cancelled_child_result: "child-cancelled".into(),
    }
}

pub async fn root(store: &dyn TaskStore, mode: TaskMode) -> TaskLease {
    store.admit(admission()).await.unwrap();
    let lease = store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    store
        .open_graph(lease, definition(mode))
        .await
        .unwrap()
        .unwrap();
    lease
}

pub fn child(root: TaskLease, ordinal: u32) -> GraphChildAdmission {
    let mut task = admission();
    task.task_type = definition(TaskMode::Map).child_type;
    GraphChildAdmission {
        root,
        ordinal,
        key: ChildKey::new(ordinal.to_string()).unwrap(),
        task,
    }
}

pub fn child_claim(owner: u8) -> TaskClaim {
    TaskClaim {
        declarations: vec![definition(TaskMode::Map).child_type],
        ..claim(owner)
    }
}

pub fn children(root: TaskLease, after: Option<u32>, limit: usize) -> GraphChildrenQuery {
    GraphChildrenQuery { root, after, limit }
}

pub fn checkpoint(root: TaskLease, emitted: u32) -> GraphMapCheckpoint {
    GraphMapCheckpoint {
        root,
        emitted,
        mapper_state: Some("mapper-state".into()),
    }
}
