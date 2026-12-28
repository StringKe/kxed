use super::{
    DEFAULT_REFRESH_COALESCE, MIN_REFRESH_COALESCE, MIN_REFRESH_INTERVAL, RefreshDriver,
    RefreshPolicy, RefreshTick, is_user_interacting,
};
use crate::live::StreamSource;
use crate::store::rendered::RenderedCollections;
use crate::{EventCtx, MountCtx, MountReason, StreamItem, StreamSpec, Viewer};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

fn take_custom_stream(spec: StreamSpec) -> crate::LiveStream {
    match spec.source {
        StreamSource::Custom(stream) => stream.into_inner().expect("custom stream mutex"),
        StreamSource::Procedure { .. } => panic!("expected custom stream"),
    }
}

fn mount_ctx(viewer: &Viewer) -> MountCtx<'_> {
    MountCtx::new(
        "/orders",
        Arc::from("/orders"),
        BTreeMap::new(),
        None,
        viewer,
        MountReason::Initial,
    )
}

fn event_ctx_with_store(viewer: &Viewer, store: Value) -> EventCtx<'_> {
    let mut ctx = EventCtx::new(viewer);
    ctx.set_fields(Some((
        Arc::new(store),
        Arc::new(RenderedCollections::default()),
    )));
    ctx
}

#[test]
fn policy_defaults_clamping_and_empty_checks() {
    let empty = RefreshPolicy::default();
    assert!(empty.is_empty());
    assert_eq!(empty.coalesce_window(), DEFAULT_REFRESH_COALESCE);
    assert_eq!(empty.poll_interval(), None);
    assert_eq!(empty.max_poll_count(), None);
    assert!(format!("{empty:?}").contains("RefreshPolicy"));

    let blank_topic = RefreshPolicy::new().topic("");
    assert!(blank_topic.is_empty());

    let clamped = RefreshPolicy::every(Duration::from_millis(10))
        .coalesce_within(Duration::from_millis(5))
        .topic("orders");
    assert!(!clamped.is_empty());
    assert_eq!(clamped.poll_interval(), Some(MIN_REFRESH_INTERVAL));
    assert_eq!(clamped.coalesce_window(), MIN_REFRESH_COALESCE);

    let valid = RefreshPolicy::on_topic("orders")
        .refresh_every(Duration::from_secs(5))
        .coalesce_within(Duration::from_millis(250));
    assert_eq!(valid.poll_interval(), Some(Duration::from_secs(5)));
    assert_eq!(valid.coalesce_window(), Duration::from_millis(250));

    let unchecked = RefreshPolicy::new()
        .refresh_every_unchecked(Duration::from_millis(5))
        .coalesce_within_unchecked(Duration::from_millis(5));
    assert_eq!(unchecked.poll_interval(), Some(Duration::from_millis(5)));
    assert_eq!(unchecked.coalesce_window(), Duration::from_millis(5));
}

#[test]
fn resolve_topics_deduplicates_filters_empty_and_uses_viewer() {
    let policy = RefreshPolicy::on_topic("orders")
        .topic("")
        .topic_for(|v| v.tenant().map(|t| format!("tenant:{t}:orders")))
        .topic("orders")
        .topic_for(|_| Some(String::new()))
        .topic_for(|v| v.subject().map(|sub| format!("user:{sub}")))
        .topic("invoices");
    assert!(!policy.is_empty());

    let anon = Viewer::anonymous();
    assert_eq!(policy.resolve_topics(&anon), vec!["orders", "invoices"]);

    let authed = Viewer::authenticated("u-1").with_tenant("t-9");
    let expected = vec!["orders", "tenant:t-9:orders", "user:u-1", "invoices"];
    assert_eq!(policy.resolve_topics(&authed), expected);

    let mut driver = RefreshDriver::new(Some(policy));
    let mut ctx = mount_ctx(&authed);
    driver.mount(&mut ctx);
    assert_eq!(ctx.subscribed_topics(), expected);
}

#[test]
fn on_topic_coalesces_signals_and_skips_render() {
    let policy = RefreshPolicy::on_topic("orders")
        .topic_for(|v| v.subject().map(|sub| format!("user:{sub}")))
        .coalesce_within(Duration::from_millis(200));
    let authed = Viewer::authenticated("u-7");
    let mut driver = RefreshDriver::new(Some(policy));
    let mut mctx = mount_ctx(&authed);
    driver.mount(&mut mctx);

    let mut miss_ctx = EventCtx::new(&authed);
    assert!(!driver.on_topic("other", &mut miss_ctx, "$fly-list"));
    assert!(!driver.on_topic("", &mut miss_ctx, "$fly-list"));
    assert!(miss_ctx.will_render_page());
    assert!(miss_ctx.into_output().streams.is_empty());

    let mut hit_ctx = EventCtx::new(&authed);
    assert!(driver.on_topic("orders", &mut hit_ctx, "$fly-list"));
    assert!(!hit_ctx.will_render_page());
    assert!(driver.on_topic("user:u-7", &mut hit_ctx, "$fly-list"));
    let out = hit_ctx.into_output();
    assert!(!out.render_page);
    assert_eq!(out.streams.len(), 1);
    assert_eq!(out.streams[0].key(), "$fly-list.flush");

    let other = StreamItem::new("$fly-other.flush".into(), Value::Null);
    assert_eq!(
        driver.on_stream("$fly-list", &other, false),
        RefreshTick::Ignored
    );

    let flush = StreamItem::new("$fly-list.flush".into(), Value::Null);
    assert_eq!(
        driver.on_stream("$fly-list", &flush, false),
        RefreshTick::Reload
    );
    assert_eq!(
        driver.on_stream("$fly-list", &flush, false),
        RefreshTick::Ignored
    );

    let mut reopen_ctx = EventCtx::new(&authed);
    assert!(driver.on_topic("orders", &mut reopen_ctx, "$fly-list"));
    assert_eq!(reopen_ctx.into_output().streams.len(), 1);
}

#[test]
fn busy_defers_flush_and_poll_until_idle() {
    let policy = RefreshPolicy::on_topic("orders")
        .refresh_every(Duration::from_secs(2))
        .max_polls(1);
    let viewer = Viewer::anonymous();
    let mut driver = RefreshDriver::new(Some(policy));
    let mut mctx = mount_ctx(&viewer);
    driver.mount(&mut mctx);

    let mut ctx = EventCtx::new(&viewer);
    assert!(driver.on_topic("orders", &mut ctx, "$fly-list"));
    let flush = StreamItem::new("$fly-list.flush".into(), Value::Null);
    assert_eq!(
        driver.on_stream("$fly-list", &flush, true),
        RefreshTick::Deferred
    );
    assert!(!driver.take_deferred(true));
    assert!(driver.take_deferred(false));
    assert!(!driver.take_deferred(false));

    let poll = StreamItem::new("$fly-list.poll".into(), Value::Null);
    assert_eq!(
        driver.on_stream("$fly-list", &poll, true),
        RefreshTick::Deferred
    );
    assert_eq!(driver.streams("$fly-list", true).len(), 1);
    assert!(driver.take_deferred(false));

    assert_eq!(
        driver.on_stream("$fly-list", &poll, false),
        RefreshTick::Reload
    );
    assert!(driver.streams("$fly-list", true).is_empty());

    driver.reset_polls();
    assert_eq!(driver.streams("$fly-list", true).len(), 1);
}

#[test]
fn predicates_gate_polling_streams() {
    let default_policy = RefreshPolicy::every(Duration::from_secs(2));
    assert!(default_policy.should_poll_rows(&[]));
    assert!(default_policy.should_poll_record(&json!({})));

    let rows_policy = RefreshPolicy::every(Duration::from_secs(2))
        .while_any_row(|row| row.get("status").and_then(Value::as_str) == Some("pending"));
    let active_rows = vec![json!({"status": "done"}), json!({"status": "pending"})];
    let settled_rows = vec![json!({"status": "done"})];
    assert!(rows_policy.should_poll_rows(&active_rows));
    assert!(!rows_policy.should_poll_rows(&settled_rows));

    let driver = RefreshDriver::new(Some(rows_policy.clone()));
    assert_eq!(
        driver
            .streams("$fly-list", rows_policy.should_poll_rows(&active_rows))
            .len(),
        1
    );
    assert!(
        driver
            .streams("$fly-list", rows_policy.should_poll_rows(&settled_rows))
            .is_empty()
    );
    assert_eq!(
        driver.policy().and_then(RefreshPolicy::poll_interval),
        Some(Duration::from_secs(2))
    );

    let batch_policy = RefreshPolicy::every(Duration::from_secs(2)).while_rows(|r| r.len() > 1);
    assert!(batch_policy.should_poll_rows(&active_rows));
    assert!(!batch_policy.should_poll_rows(&settled_rows));

    let record_policy = RefreshPolicy::every(Duration::from_secs(2))
        .while_record(|record| record.get("state").and_then(Value::as_str) != Some("settled"));
    assert!(record_policy.should_poll_record(&json!({"state": "running"})));
    assert!(!record_policy.should_poll_record(&json!({"state": "settled"})));
}

#[test]
fn interaction_detects_drafts_previews_modals_and_drawers() {
    let viewer = Viewer::anonymous();
    let empty_ctx = EventCtx::new(&viewer);
    assert!(!is_user_interacting(&empty_ctx, false, false));
    assert!(is_user_interacting(&empty_ctx, true, false));
    assert!(is_user_interacting(&empty_ctx, false, true));

    for (store, expected) in [
        (json!({"$ui:modal:delete": true}), true),
        (json!({"$ui:modal:confirm": "true"}), true),
        (json!({"$ui:modal:delete": false, "$ui:other": true}), false),
        (json!({"$drawer": {"orders-filters": true}}), true),
        (json!({"$drawer": {"orders-filters": false}}), false),
    ] {
        let ctx = event_ctx_with_store(&viewer, store);
        assert_eq!(is_user_interacting(&ctx, false, false), expected);
    }
}

#[tokio::test]
async fn flush_and_poll_streams_emit_null_ticks() {
    let policy = RefreshPolicy::on_topic("jobs")
        .refresh_every_unchecked(Duration::from_millis(5))
        .coalesce_within_unchecked(Duration::from_millis(5));
    let viewer = Viewer::anonymous();
    let mut driver = RefreshDriver::new(Some(policy));
    let mut mctx = mount_ctx(&viewer);
    driver.mount(&mut mctx);

    let mut ectx = EventCtx::new(&viewer);
    assert!(driver.on_topic("jobs", &mut ectx, "$fly-dash"));
    let mut flush_specs = ectx.into_output().streams.into_iter();
    let flush_spec = flush_specs.next().expect("flush spec");
    assert_eq!(flush_spec.key(), "$fly-dash.flush");
    let mut flush_stream = take_custom_stream(flush_spec);
    assert_eq!(
        flush_stream.next().await.transpose().expect("ok"),
        Some(Value::Null)
    );
    assert!(flush_stream.next().await.is_none());

    let mut poll_specs = driver.streams("$fly-dash", true).into_iter();
    let poll_spec = poll_specs.next().expect("poll spec");
    assert_eq!(poll_spec.key(), "$fly-dash.poll");
    let mut poll_stream = take_custom_stream(poll_spec);
    assert_eq!(
        poll_stream.next().await.transpose().expect("ok"),
        Some(Value::Null)
    );
    assert_eq!(
        poll_stream.next().await.transpose().expect("ok"),
        Some(Value::Null)
    );
}
