//! outbox、relay、导入与重建的同步合同。SQLite 默认运行；PostgreSQL、MySQL 与 TiDB
//! 在 `KXED_TEST_SEARCH_DATABASE_URL` 指向的隔离测试库上依次运行同一组场景，要用触发器的一组不在 TiDB 上运行。

mod abandoned;
mod changes;
mod checkpoint;
mod commands;
mod engine;
mod gap;
pub(crate) mod import;
mod inflight;
mod lease;
mod metrics;
mod overload;
mod plugin;
mod plugin_lifecycle;
mod poison;
mod purge;
mod rebuild;
mod receipt;
mod relay;
mod replay;
mod retry;
mod schema;
mod stop;
pub(crate) mod support;
mod switch;
mod unregistered;
mod unversioned;

type Scenario = for<'a> fn(
    &'a support::Fixture,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>>;

/// 两组共享库用例重建同一批表，同一测试进程里并行会互相删表，所以串行执行。
static SHARED_DATABASE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 逐个装箱后在同一个 await 点执行：内联全部场景时 debug 构建的 poll 帧累加每个场景 future，测试线程栈溢出。
async fn run_shared(scenarios: Vec<Scenario>) {
    let _exclusive = SHARED_DATABASE.lock().await;
    for scenario in scenarios {
        let fixture = support::shared().await;
        scenario(&fixture).await;
        support::drop_tables(&fixture.db).await;
        fixture.db.close_by_ref().await.unwrap();
    }
}

macro_rules! scenarios {
    ($local:ident, $shared:ident, $requires:literal; $($module:ident::$name:ident),+ $(,)?) => {
        mod $local {
            $(
                #[tokio::test]
                async fn $name() {
                    crate::sync::$module::$name(&crate::sync::support::sqlite().await).await;
                }
            )+
        }

        #[tokio::test]
        #[ignore = $requires]
        async fn $shared() {
            let scenarios: Vec<Scenario> = vec![$(|fixture| Box::pin($module::$name(fixture))),+];
            run_shared(scenarios).await;
        }
    };
}

// TiDB 不支持触发器：这组场景在 SQLite、PostgreSQL 与 MySQL 上运行，TiDB 轮次跳过 `shared_database_sync_triggers`。
scenarios!(
    sqlite_triggers,
    shared_database_sync_triggers,
    "requires KXED_TEST_SEARCH_DATABASE_URL pointing to an isolated PostgreSQL or MySQL test database";
    replay::a_replay_interrupted_by_a_storage_error_resumes,
    replay::a_dead_letter_written_during_a_replay_waits_for_the_next_call,
);

scenarios!(
    sqlite,
    shared_database_sync,
    "requires KXED_TEST_SEARCH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database";
    changes::rollback_leaves_no_outbox_rows,
    changes::changes_to_one_key_merge_into_one_write,
    changes::record_takes_the_arc_transaction_of_a_replayed_transaction,
    changes::removed_and_hidden_rows_sync_as_deletes,
    changes::status_reports_backlog_age,
    changes::invalid_changes_are_rejected,
    changes::maximum_sized_changes_are_accepted,
    changes::older_versions_do_not_overwrite_newer_documents,
    retry::retryable_outcomes_back_off_then_apply,
    retry::failures_move_to_dead_letter_and_replay,
    retry::retry_limit_moves_to_dead_letter,
    retry::unavailable_engine_does_not_consume_attempts,
    retry::an_oversized_document_goes_to_dead_letter,
    retry::batches_follow_engine_limits,
    replay::a_truncated_replay_resumes_from_next,
    overload::overloaded_items_do_not_consume_attempts,
    overload::an_unreachable_batch_holds_back_the_rest_of_its_index,
    overload::an_unreachable_index_backs_off_on_its_own_count,
    unregistered::an_unregistered_index_backs_off_until_a_registering_relay_writes_it,
    relay::concurrent_relays_process_each_row_once,
    relay::expired_leases_are_taken_over,
    relay::stopped_relay_surrenders_its_round,
    relay::a_hung_engine_write_is_abandoned_at_the_round_deadline,
    relay::a_timed_out_write_keeps_its_lease_through_stop,
    relay::surrender_is_bounded_by_the_release_deadline,
    relay::a_database_error_round_refunds_its_claim,
    relay::a_cancelled_manual_round_surrenders_its_claim,
    relay::a_stopping_relay_refuses_manual_rounds,
    stop::an_idle_relay_surrenders_by_a_release_published_after_stop,
    stop::a_manual_round_past_its_deadline_is_surrendered_at_stop,
    inflight::an_unversioned_write_in_flight_keeps_its_lease_through_stop,
    inflight::an_unversioned_write_in_flight_survives_a_cancelled_manual_round,
    lease::a_taken_over_lease_settles_no_dead_letter,
    lease::a_partly_taken_over_batch_dead_letters_only_held_keys,
    lease::a_blocked_claim_is_bounded_by_the_lease,
    gap::a_dropped_index_is_ensured_again,
    gap::a_rebuild_gap_keeps_double_writing,
    schema::migrate_skips_ddl_while_writers_hold_the_outbox,
    schema::blocked_migration_fails_closed,
    schema::a_dropped_claim_index_is_rebuilt,
    rebuild::a_rejecting_rebuild_target_is_abandoned_without_failing_the_index,
    rebuild::abandon_rebuild_stops_double_writes_and_drops_the_target,
    rebuild::an_abandoned_preparing_target_is_dropped_after_the_caller_leaves,
    import::import_resumes_from_its_checkpoint,
    import::an_oversized_document_is_dead_lettered_by_import,
    import::an_overloaded_import_item_fails_the_page_without_dead_letters,
    import::changes_older_than_an_import_are_reissued,
    import::reindex_switches_the_alias_without_losing_writes,
    import::reindex_retry_after_a_lost_swap_reply_keeps_the_live_index,
    import::reindex_retry_ignores_an_echoed_alias_target,
    import::an_unreachable_rebuild_import_does_not_switch,
    checkpoint::a_page_committed_twice_keeps_one_dead_letter_and_the_later_checkpoint,
    unversioned::an_unversioned_import_retry_rereads_the_rows,
    unversioned::an_unversioned_import_requeues_rows_changed_during_its_write,
    unversioned::a_dropped_unversioned_import_still_requeues_overwritten_rows,
    unversioned::a_failed_unversioned_import_page_requeues_its_written_chunks,
    switch::a_switching_rebuild_is_neither_abandoned_nor_missed,
    switch::concurrent_reindexes_share_one_physical_index,
    switch::a_failed_flush_after_the_switch_still_drops_the_previous_index,
    switch::a_reindex_cancelled_after_the_switch_still_drops_the_previous_index,
    switch::a_reindex_cancelled_during_the_swap_still_finishes_the_switch,
    switch::a_rebuild_interrupted_at_ensure_resumes_its_target,
    switch::a_rebuild_whose_index_was_never_created_ensures_it_on_resume,
    switch::a_rebuild_ignores_changes_until_its_index_is_created,
    poison::a_panicking_callback_dead_letters_only_its_row,
    poison::an_undecodable_row_fails_alone,
);
