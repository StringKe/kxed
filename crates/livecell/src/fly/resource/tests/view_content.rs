//! P1 标准详情主题组合 `view_content` 测试：验证同一主题内有序混排普通 `Schema` 摘要与多张已登记 `EmbeddedRelation`，
//! 独立分页/筛选/报错/重试与 URL 同步，以及显式编排后不在底部重复渲染关联区。

use crate::fly::resource::{
    EmbeddedRelation, ListPage, ResourceAccess, ResourceContract, ResourceError, ResourceReply,
    ResourceRoutes, ViewContent, ViewPage, ViewTab, ACTION_SELECT_VIEW_TAB,
};
use crate::sdui::table::{MemoryRecords, RecordError, RecordPage, RecordSource, TableQuery};
use crate::sdui::{
    Effect, Infolist, LivecellRuntime, Schema, Section, TextEntry, TextInput, Viewer,
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Clone)]
struct LedgerRows {
    rows: Vec<Value>,
    fail_once: Arc<AtomicBool>,
}

impl LedgerRows {
    fn new(prefix: &str, count: usize) -> Self {
        let rows = (1..=count)
            .map(|i| json!({ "id": i, "title": format!("{prefix}-{i}") }))
            .collect();
        Self {
            rows,
            fail_once: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl ResourceContract for LedgerRows {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "流水".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title").label("流水号"))
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().with_per_page(1)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        if self.fail_once.load(Ordering::SeqCst) {
            return Err(ResourceError::from(RecordError::new(
                "ledger temporarily unavailable",
            )));
        }
        Ok(MemoryRecords::new(self.rows.clone()).load(query).await?)
    }
}

#[derive(Clone)]
struct MemberResource {
    deposits: LedgerRows,
    payouts: LedgerRows,
    rewards: LedgerRows,
    deposit_builds: Arc<AtomicUsize>,
    payout_builds: Arc<AtomicUsize>,
    reward_builds: Arc<AtomicUsize>,
}

impl ResourceContract for MemberResource {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "会员".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/members")
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").label("会员名"))
    }

    fn detail_fields() -> &'static [&'static str] {
        &["balance"]
    }

    fn embedded_relations(&self) -> Vec<EmbeddedRelation<u64>> {
        let deposits = self.deposits.clone();
        let payouts = self.payouts.clone();
        let rewards = self.rewards.clone();
        let db = self.deposit_builds.clone();
        let pb = self.payout_builds.clone();
        let rb = self.reward_builds.clone();
        vec![
            EmbeddedRelation::configured("deposits", "存款记录", move |_: u64| {
                db.fetch_add(1, Ordering::SeqCst);
                ListPage::make(deposits.clone())
            })
            .badge(3),
            EmbeddedRelation::configured("payouts", "派彩记录", move |_: u64| {
                pb.fetch_add(1, Ordering::SeqCst);
                ListPage::make(payouts.clone())
            })
            .badge(2),
            EmbeddedRelation::configured("rewards", "活动记录", move |_: u64| {
                rb.fetch_add(1, Ordering::SeqCst);
                ListPage::make(rewards.clone())
            }),
        ]
    }

    fn view_content(&self, record: &Value) -> Option<ViewContent> {
        let summary =
            Schema::new().component(Section::make("资金摘要").schema(Schema::new().component(
                Infolist::make(record.clone()).entry(TextEntry::make("balance").label("当前余额")),
            )));
        Some(
            ViewContent::new()
                .tab(ViewTab::new("overview", "概览").detail())
                .tab(
                    ViewTab::new("funds", "资金")
                        .schema(summary)
                        .relation("deposits")
                        .relation("payouts"),
                )
                .tab(ViewTab::new("activity", "活动").relation("rewards")),
        )
    }

    fn access(&self, _: &Viewer, _: Option<&u64>) -> impl ResourceReply<ResourceAccess> {
        async { Ok(ResourceAccess::all()) }
    }

    fn find(&self, _: &Viewer, id: &u64) -> impl ResourceReply<Value> {
        let id = *id;
        async move { Ok(json!({ "id": id, "name": "Alice", "balance": "1,250.00 USDT" })) }
    }
}

#[test]
fn view_content_validation_reports_missing_duplicate_and_unplaced_relations() {
    let content = ViewContent::new().tab(
        ViewTab::new("funds", "资金")
            .relation("deposits")
            .relation("deposits")
            .relation("ghost"),
    );
    let report = content.validate_relations(&["deposits", "payouts"]);
    assert!(!report.is_clean());
    assert_eq!(report.missing, vec!["ghost"]);
    assert_eq!(report.duplicate, vec!["deposits"]);
    assert_eq!(report.unplaced, vec!["payouts"]);
}

#[tokio::test]
async fn view_content_composes_schema_and_multiple_isolated_relations_without_duplicate_bottom_bar()
{
    let deposits = LedgerRows::new("DEP", 3);
    let payouts = LedgerRows::new("PAY", 2);
    let rewards = LedgerRows::new("RWD", 1);
    let deposit_builds = Arc::new(AtomicUsize::new(0));
    let payout_builds = Arc::new(AtomicUsize::new(0));
    let reward_builds = Arc::new(AtomicUsize::new(0));

    let member = MemberResource {
        deposits: deposits.clone(),
        payouts: payouts.clone(),
        rewards: rewards.clone(),
        deposit_builds: deposit_builds.clone(),
        payout_builds: payout_builds.clone(),
        reward_builds: reward_builds.clone(),
    };

    let runtime = LivecellRuntime::default();
    let m = member.clone();
    runtime
        .page("/members/{id}", move || {
            let relations = m.embedded_relations();
            ViewPage::make(m.clone()).relations(relations)
        })
        .unwrap();

    // 1. 默认进入「概览」：不构造任何关联子表，且底部不重复渲染 data-kxed-embedded-relations。
    let mut view = runtime
        .test("/members/1", Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(deposit_builds.load(Ordering::SeqCst), 0);
    assert_eq!(payout_builds.load(Ordering::SeqCst), 0);
    assert_eq!(reward_builds.load(Ordering::SeqCst), 0);
    assert!(view.html().contains("data-kxed-view-content=\"true\""));
    assert!(
        !view
            .html()
            .contains("data-kxed-embedded-relations=\"true\""),
        "explicit view_content must not render bottom embedded_relations a second time"
    );

    // 2. 切到「资金」页签：按顺序渲染 资金摘要 -> 存款记录 -> 派彩记录，仍不构造「活动」。
    let switched = view
        .call(ACTION_SELECT_VIEW_TAB, [json!("funds")])
        .await
        .unwrap();
    assert_eq!(switched.error, None);
    assert_eq!(deposit_builds.load(Ordering::SeqCst), 1);
    assert_eq!(payout_builds.load(Ordering::SeqCst), 1);
    assert_eq!(reward_builds.load(Ordering::SeqCst), 0);
    let html = view.html();
    let pos_summary = html.find("资金摘要").expect("summary missing");
    let pos_deposits = html
        .find("data-kxed-view-block=\"relation:deposits\"")
        .expect("deposits missing");
    let pos_payouts = html
        .find("data-kxed-view-block=\"relation:payouts\"")
        .expect("payouts missing");
    assert!(pos_summary < pos_deposits && pos_deposits < pos_payouts);
    assert!(html.contains("1,250.00 USDT"), "{html}");
    assert!(html.contains("DEP-1"), "{html}");
    assert!(html.contains("PAY-1"), "{html}");
    assert!(!html.contains("data-kxed-embedded-relations=\"true\""));

    let layout = view.layout_summary();
    let idx_summary = layout.find("block: schema").expect(&layout);
    let idx_dep = layout.find("block: relation:deposits").expect(&layout);
    let idx_pay = layout.find("block: relation:payouts").expect(&layout);
    assert!(idx_summary < idx_dep && idx_dep < idx_pay, "{layout}");

    // 3. 独立翻页与 URL 同步：存款翻到第 2 页时派彩留在第 1 页；再翻派彩到第 2 页时保留存款第 2 页。
    let dep_effects = view
        .set("field:$table.deposits.page", 2)
        .sync()
        .await
        .unwrap()
        .effects
        .clone();
    assert!(view.html().contains("DEP-2"), "{}", view.html());
    assert!(view.html().contains("PAY-1"), "{}", view.html());
    assert!(
        dep_effects.iter().any(|e| matches!(
            e,
            Effect::Navigate { url } if url.contains("tab=funds") && url.contains("deposits_page=2")
        )),
        "{dep_effects:?}"
    );

    let pay_effects = view
        .set("field:$table.payouts.page", 2)
        .sync()
        .await
        .unwrap()
        .effects
        .clone();
    assert!(view.html().contains("DEP-2"), "{}", view.html());
    assert!(view.html().contains("PAY-2"), "{}", view.html());
    assert!(
        pay_effects.iter().any(|e| matches!(
            e,
            Effect::Navigate { url }
                if url.contains("tab=funds")
                    && url.contains("deposits_page=2")
                    && url.contains("payouts_page=2")
        )),
        "{pay_effects:?}"
    );

    // 4. 单表失败与重试隔离：存款表查询失败时派彩表继续正常展示，存款表重试后恢复。
    deposits.fail_once.store(true, Ordering::SeqCst);
    let mut partial_fail = runtime
        .test("/members/1?tab=funds", Viewer::anonymous())
        .await
        .unwrap();
    assert!(
        partial_fail.html().contains("PAY-1"),
        "healthy sibling table must keep rendering when deposits fails"
    );
    assert!(
        !partial_fail.html().contains("DEP-1"),
        "failed deposits table should not render stale rows"
    );

    deposits.fail_once.store(false, Ordering::SeqCst);
    partial_fail
        .call("$table.deposits.$reload", [])
        .await
        .unwrap();
    assert!(
        partial_fail.html().contains("DEP-1"),
        "{}",
        partial_fail.html()
    );
    assert!(
        partial_fail.html().contains("PAY-1"),
        "{}",
        partial_fail.html()
    );

    // 5. 兼容旧 `?relation=deposits` 链接：自动定位到包含 deposits 的 funds 主题。
    let legacy = runtime
        .mount("/members/1", Some("relation=deposits"), Viewer::anonymous())
        .await
        .unwrap();
    assert!(
        legacy.html.contains("data-kxed-view-panel=\"funds\""),
        "{}",
        legacy.html
    );
}
