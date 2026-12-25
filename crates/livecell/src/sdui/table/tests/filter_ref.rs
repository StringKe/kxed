//! `<表>_fref` 筛选快照缺失（过期、切槽位或跨用户）时 `TableState` 的默认 fail-closed 行为与恢复路径。

use super::support::{Render, strip_kx_anchors, update};
use crate::sdui::table::state::{FILTER_RESET, FILTER_SUBMIT, LoadStatus, TableEvent, TableState};
use crate::sdui::table::{
    AdvancedSearch, BatchTextFilter, Record, RecordPage, Table, TableQuery, TextColumn,
    record_loader,
};
use crate::sdui::{ComponentEvent, ComponentOperation, Language, SchemaComponentExt, Viewer};
use kxed_i18n::Locale;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn call_params(target: &str, params: Vec<Value>) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({}),
        operation: ComponentOperation::Call {
            params,
            metadata: Value::Null,
        },
    }
}

fn batch_caps() -> crate::sdui::table::TableCapabilities {
    AdvancedSearch::new()
        .section("批量", |s| {
            s.full_width(BatchTextFilter::make("accounts").label("会员账号"))
        })
        .capabilities()
}

fn counting_source(calls: Arc<AtomicUsize>) -> crate::sdui::table::SharedRecordSource {
    record_loader(move |_query| {
        let calls = calls.clone();
        async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(RecordPage::new(vec![Record::new(
                "1",
                json!({"id": "1", "account": "acc_0001"}),
            )])
            .with_total(1))
        }
    })
}

#[tokio::test]
async fn missing_filter_ref_fails_closed_on_read_and_load_without_calling_source() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut state = TableState::new("members", counting_source(calls.clone()))
        .with_defaults(TableQuery::new().with_per_page(10))
        .declare(batch_caps())
        .with_viewer_scope(crate::sdui::table::viewer_scope(&Viewer::authenticated(
            "alice",
        )));

    // 先加载一页正常数据，确认旧快照会在遇到失效 fref 时被彻底清空。
    state.read_location("/members", None);
    state.load().await;
    assert_eq!(state.status(), &LoadStatus::Ready);
    assert_eq!(state.records().len(), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // 模拟快照过期或跨槽位切实例后翻页：fref 句柄在当前进程快照仓里不存在。
    state.read_location(
        "/members",
        Some("members_fref=deadbeefdeadbeefdeadbeefdeadbeef&members_page=2"),
    );
    assert!(state.has_missing_filter_ref());
    assert!(state.records().is_empty());
    assert!(state.status().is_failed());
    let err = state.status().error().expect("expired filter error");
    assert!(!err.is_retryable());
    let zh = Language::new(Locale::parse("zh-CN").expect("zh-CN locale"), None);
    assert_eq!(err.localized_message(&zh), "筛选条件已过期，请重新筛选");

    // 调用 load() 绝不能落到数据源查询未筛选全量数据。
    state.load().await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(state.records().is_empty());
    assert!(state.status().is_failed());

    // 在过期态下继续翻页，仍然 fail-closed，不会静默放行未筛选数据。
    let outcome = state
        .handle_event(&update("field:$table.members.page", json!(3)))
        .await;
    assert_eq!(outcome, TableEvent::Reload);
    assert!(state.has_missing_filter_ref());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(state.records().is_empty());
    assert!(state.status().is_failed());

    // 渲染表体应展示错误提示与重置筛选链接，不展示未筛选行。
    let table = Table::make(&state).column(TextColumn::make("account").label("账号"));
    let html = strip_kx_anchors(&table.render_schema_to_string(&Render::empty().ctx()));
    assert!(html.contains("data-state=\"error\""), "{html}");
    assert!(
        html.contains("The active filter snapshot has expired"),
        "{html}"
    );
    assert!(html.contains("href=\"/members\""), "{html}");
    assert!(!html.contains("acc_0001"), "{html}");
}

#[tokio::test]
async fn reset_and_resubmit_recover_from_missing_filter_ref() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut state = TableState::new("members", counting_source(calls.clone()))
        .with_defaults(TableQuery::new().with_per_page(10))
        .declare(batch_caps())
        .with_viewer_scope(crate::sdui::table::viewer_scope(&Viewer::authenticated(
            "alice",
        )));

    state.read_location(
        "/members",
        Some("members_fref=0123456789abcdef0123456789abcdef"),
    );
    state.load().await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(state.has_missing_filter_ref());

    // 即使重置前后的 TableQuery 同为默认空筛选，重置也必须清除过期态并触发重载。
    let reset_outcome = state
        .handle_event(&call_params(
            "$table.members.$filters",
            vec![json!(FILTER_RESET)],
        ))
        .await;
    assert_eq!(reset_outcome, TableEvent::Reload);
    assert!(!state.has_missing_filter_ref());
    assert_eq!(state.status(), &LoadStatus::Ready);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(state.records().len(), 1);

    // 再次进入过期态，提交新筛选草稿后恢复正常取数。
    state.read_location(
        "/members",
        Some("members_fref=fedcba9876543210fedcba9876543210"),
    );
    state.load().await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(state.has_missing_filter_ref());

    assert_eq!(
        state.apply_event(&update(
            "field:$table.members.draft_accounts",
            json!("acc_0001")
        )),
        TableEvent::Unchanged
    );
    let submit_outcome = state
        .handle_event(&call_params(
            "$table.members.$filters",
            vec![json!(FILTER_SUBMIT)],
        ))
        .await;
    assert_eq!(submit_outcome, TableEvent::Reload);
    assert!(!state.has_missing_filter_ref());
    assert_eq!(state.status(), &LoadStatus::Ready);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
