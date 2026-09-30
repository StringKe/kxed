//! outbox、relay、导入与重建的同步合同。SQLite 默认运行；PostgreSQL、MySQL 与 TiDB
//! 在 `KXED_TEST_SEARCH_DATABASE_URL` 指向的隔离测试库上依次运行同一组场景。

mod changes;
mod engine;
mod fixture;
mod import;
mod metrics;
mod plugin;
mod relay;
mod retry;

macro_rules! scenarios {
    ($($module:ident::$name:ident),+ $(,)?) => {
        mod sqlite {
            $(
                #[tokio::test]
                async fn $name() {
                    crate::$module::$name(&crate::fixture::sqlite().await).await;
                }
            )+
        }

        #[tokio::test]
        #[ignore = "requires KXED_TEST_SEARCH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
        async fn shared_database_sync() {
            $(
                let fixture = fixture::shared().await;
                $module::$name(&fixture).await;
                fixture::drop_tables(&fixture.db).await;
                fixture.db.close_by_ref().await.unwrap();
            )+
        }
    };
}

scenarios!(
    changes::rollback_leaves_no_outbox_rows,
    changes::changes_to_one_key_merge_into_one_write,
    changes::removed_and_hidden_rows_sync_as_deletes,
    changes::status_reports_backlog_age,
    changes::invalid_changes_are_rejected,
    changes::older_versions_do_not_overwrite_newer_documents,
    retry::retryable_outcomes_back_off_then_apply,
    retry::failures_move_to_dead_letter_and_replay,
    retry::retry_limit_moves_to_dead_letter,
    retry::unavailable_engine_does_not_consume_attempts,
    retry::batches_follow_engine_limits,
    relay::concurrent_relays_process_each_row_once,
    relay::expired_leases_are_taken_over,
    relay::stopped_relay_surrenders_its_round,
    import::import_resumes_from_its_checkpoint,
    import::changes_older_than_an_import_are_reissued,
    import::reindex_switches_the_alias_without_losing_writes,
    import::reindex_retry_after_a_lost_swap_reply_keeps_the_live_index,
    import::reindex_retry_ignores_an_echoed_alias_target,
);
