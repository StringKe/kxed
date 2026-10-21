//! 内部字段、函数、测试辅助与源码注释措辞的改名：不属于公开 API，没有 UPGRADING 小节，不进 `upgrading_links` 的名单。
//! `removed_names` 照常扫文档与生产源码的注释和字符串，`code_identifiers` 另扫 Rust 代码里标识符形态的旧名，以及测试文件与内联测试模块的注释和字符串。

/// （已改的名字, 现行写法）；匹配规则与 `REMOVED` 相同。
#[rustfmt::skip]
pub(in crate::docs_check) const INTERNAL: &[(&str, &str)] = &[
    ("filters_visible", "visible_filter_count"),
    ("hide_on_single_page", "hidden_on_single_page"),
    ("login_limit_saturated", "AuthMetrics::login_limit_saturation"),
    ("store_pool_exhausted", "AuthMetrics::store_pool_exhaustion"),
    ("durable_skipped", "durable_skip"),
    ("record_durable_skipped", "record_durable_skip"),
    ("durable_skipped_by_name", "durable_skip_by_name"),
    ("ask_cancel_sent", "ask_cancel_sends"),
    ("ask_cancel_received", "ask_cancel_receives"),
    ("ask_cancel_tombstone_evicted", "ask_cancel_tombstone_evictions"),
    ("silent_session_reaped", "silent_session_reaps"),
    ("user_convergence_suppressed", "user_convergence_suppressions"),
    ("record_session_closed", "record_session_close"),
    ("record_cron_reconcile_retired", "record_cron_reconcile_retire"),
    ("record_reconcile_retired", "record_reconcile_retire"),
    ("reconcile_retired", "reconcile_retires"),
    ("record_tombstone_evicted", "record_tombstone_evict"),
    ("tombstone_evicted", "tombstone_evictions"),
    ("record_started", "record_start"),
    ("same_data", "TableQuery::has_same_data"),
    ("跨进程身份", "跨进程声明名"),
    ("cross-process identity", "cross-process declaration name"),
    ("lease TTL", "lease_duration"),
    ("control deadline", "control timeout"),
    ("lease tick", "watch loop 续约（间隔是 residents.placement.lease_renew_interval）"),
];
