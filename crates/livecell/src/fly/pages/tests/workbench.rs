//! 声明式工作台（`PageWorkbench` + `RefreshPlan`）验收测试：
//! 以「按市场配置规则 + 商品落地价预览」为标杆，验证一处登记刷新规则覆盖
//! 切市场 Tab、保存表单、执行页头动作全部自动刷新，且切换市场重置页码不串数据、撤权自动清空状态。

use super::admin_panel;
use crate::fly::pages::{
    PageBody, PageContract, PageScope, PageWorkbench, RefreshPlan, RefreshTarget,
};
use crate::fly::parts::{FlyForm, FlyFormRender, FlyTable, PageTabItem, PageTabs};
use crate::fly::{ResourceAction, ResourceError};
use crate::sdui::table::{MemoryRecords, Table, TableQuery, TextColumn};
use crate::sdui::{
    EventCtx, Infolist, LivecellRuntime, PageLanguage, Schema, TextEntry, TextInput, Viewer,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct RulesStore {
    rates: Arc<Mutex<BTreeMap<String, (String, u32)>>>,
    allowed: Arc<AtomicBool>,
}

impl RulesStore {
    fn seed() -> Self {
        let mut map = BTreeMap::new();
        map.insert("cn".to_owned(), ("CN-10".to_owned(), 1));
        map.insert("us".to_owned(), ("US-20".to_owned(), 1));
        Self {
            rates: Arc::new(Mutex::new(map)),
            allowed: Arc::new(AtomicBool::new(true)),
        }
    }

    fn get(&self, market: &str) -> (String, u32) {
        self.rates
            .lock()
            .unwrap()
            .get(market)
            .cloned()
            .unwrap_or_else(|| ("CN-10".to_owned(), 1))
    }

    fn save(&self, market: &str, rate: String) -> (String, u32) {
        let mut guard = self.rates.lock().unwrap();
        let next_batch = guard.get(market).map(|(_, b)| b + 1).unwrap_or(1);
        guard.insert(market.to_owned(), (rate.clone(), next_batch));
        (rate, next_batch)
    }

    fn bump_batch(&self, market: &str) {
        let mut guard = self.rates.lock().unwrap();
        if let Some((_, batch)) = guard.get_mut(market) {
            *batch += 1;
        }
    }
}

struct DeclarativeMarketPage {
    store: RulesStore,
    active_market: String,
    rate: String,
    batch: u32,
}

impl DeclarativeMarketPage {
    fn new(store: RulesStore) -> Self {
        let (rate, batch) = store.get("cn");
        Self {
            store,
            active_market: "cn".to_owned(),
            rate,
            batch,
        }
    }

    fn schema() -> Schema {
        Schema::new().component(TextInput::make("rate").label("税率标签").required())
    }

    fn preview_rows(&self, market: &str) -> MemoryRecords {
        let (rate, batch) = self.store.get(market);
        let rows = (1..=4).map(move |idx| {
            json!({
                "id": format!("{market}-{idx}"),
                "item": format!("{market}-item-{idx}"),
                "quote": format!("{rate}#b{batch}"),
            })
        });
        MemoryRecords::new(rows)
    }
}

impl PageContract for DeclarativeMarketPage {
    fn route() -> &'static str {
        "declarative-market"
    }

    fn localized_label(_page: &impl PageLanguage) -> String {
        "声明式市场规则".to_owned()
    }

    async fn allows(&self, _viewer: &Viewer) -> Result<bool, ResourceError> {
        Ok(self.store.allowed.load(Ordering::SeqCst))
    }

    fn configure(&self, wb: &mut PageWorkbench<Self>) {
        let tabs = PageTabs::new([
            PageTabItem::new("cn", "中国区"),
            PageTabItem::new("us", "北美区"),
        ])
        .query_key("market")
        .reset_query_keys(["preview_page"]);
        let form = FlyForm::new().without_confirm_leave();
        let table = FlyTable::new("preview", MemoryRecords::new([]), |state| {
            Table::make(state)
                .column(TextColumn::make("item").label("商品"))
                .column(TextColumn::make("quote").label("报价"))
        })
        .defaults(TableQuery::new().with_per_page(2));

        wb.tabs("market", tabs)
            .form(
                "rule",
                form,
                |_, _| Self::schema(),
                |page, _| json!({ "rate": page.rate }),
                |page, scope, data| {
                    let store = page.store.clone();
                    let market = scope.get_or("market", "cn").to_owned();
                    async move {
                        let rate = data
                            .get("rate")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let (saved, _) = store.save(&market, rate);
                        Ok(json!({ "rate": saved }))
                    }
                },
            )
            .table("preview", table, |page, scope| {
                page.preview_rows(scope.get_or("market", "cn"))
            })
            .refresh(
                RefreshPlan::new()
                    .on_scope_change("market", [RefreshTarget::All])
                    .on_form_saved(
                        "rule",
                        [RefreshTarget::State, RefreshTarget::Table("preview")],
                    )
                    .on_any_action([RefreshTarget::All]),
            );
    }

    async fn sync_state(
        &mut self,
        scope: &PageScope,
        _viewer: &Viewer,
    ) -> Result<(), ResourceError> {
        let market = scope.get_or("market", "cn");
        self.active_market = market.to_owned();
        let (rate, batch) = self.store.get(market);
        self.rate = rate;
        self.batch = batch;
        Ok(())
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::page("recalc")
                .configure(|a| a.label("重算批次"))
                .success_notification("已重算"),
        ]
    }

    async fn run_action(
        &mut self,
        action: &str,
        _data: &Value,
        _ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if action == "recalc" {
            self.store.bump_batch(&self.active_market);
        }
        Ok(())
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.tabs_part("market")
            .infolist(
                Infolist::make(json!({
                    "summary": format!("{}:{}#b{}", self.active_market, self.rate, self.batch)
                }))
                .entry(TextEntry::make("summary").label("生效规则")),
            )
            .form_part("rule", FlyFormRender::new().submit_label("保存"))
            .table_part("preview");
    }
}

#[tokio::test]
async fn workbench_refreshes_declaratively_across_scope_form_and_action_without_leaking_scope() {
    let runtime = LivecellRuntime::default();
    let store = RulesStore::seed();
    let s = store.clone();
    admin_panel()
        .fly_page(move || DeclarativeMarketPage::new(s.clone()))
        .clear_on_forbidden_event()
        .register(&runtime)
        .expect("register declarative page");

    let mut page = runtime
        .test("/admin/declarative-market", Viewer::authenticated("alice"))
        .await
        .expect("mount");
    let initial = page.html().to_owned();
    assert!(initial.contains("cn:CN-10#b1"), "{initial}");
    assert!(initial.contains("cn-item-1"), "{initial}");
    assert!(initial.contains("CN-10#b1"), "{initial}");

    // 1. 翻到中国区第 2 页后切到北美区：必须重置页码并导航到 ?market=us（不含 preview_page），且内存与新页均只含 us 数据。
    page.set("field:$table.preview.page", 2)
        .sync()
        .await
        .unwrap();
    assert!(page.html().contains("cn-item-3"), "中国区第 2 页");

    let nav = page.call("$page.tab.select", [json!("us")]).await.unwrap();
    let nav_json = serde_json::to_string(&nav.effects).unwrap();
    assert!(
        nav_json.contains(r#""kind":"navigate","url":"/admin/declarative-market?market=us""#),
        "切市场应同步 URL 并清掉旧分页参数: {nav_json}"
    );
    // 跟随导航挂载北美区，同时继续在同一页验证表单保存与动作刷新。
    let mut page = runtime
        .test(
            "/admin/declarative-market?market=us",
            Viewer::authenticated("alice"),
        )
        .await
        .expect("mount us market");
    let us_html = page.html().to_owned();
    assert!(us_html.contains("us:US-20#b1"), "{us_html}");
    assert!(
        us_html.contains("us-item-1"),
        "切市场后回到第 1 页: {us_html}"
    );
    assert!(
        !us_html.contains("cn-item-"),
        "切市场绝不串旧市场数据: {us_html}"
    );

    // 2. 保存表单：无需手写 event()，自动刷新 State 与预览表。
    page.set("field:rate", "US-25")
        .submit("$resource.save")
        .await
        .unwrap();
    let after_save = page.html().to_owned();
    assert!(after_save.contains("us:US-25#b2"), "{after_save}");
    assert!(after_save.contains("US-25#b2"), "{after_save}");

    // 3. 触发页头动作：无需在 run_action 手工调 reload，自动刷新 State、Form、Table。
    page.call("$resource.action.recalc", []).await.unwrap();
    let after_action = page.html().to_owned();
    assert!(after_action.contains("us:US-25#b3"), "{after_action}");
    assert!(after_action.contains("US-25#b3"), "{after_action}");

    // 4. 权限撤销：自动清空托管部件并返回 403。
    store.allowed.store(false, Ordering::SeqCst);
    let denied = page.call("$resource.action.recalc", []).await.unwrap();
    assert_eq!(denied.error.as_ref().unwrap().code, "component_forbidden");
    let rendered = serde_json::to_string(&denied.effects).unwrap();
    assert!(!rendered.contains("us-item-1"), "{rendered}");
    assert!(rendered.contains("data-status=\\\"403\\\""), "{rendered}");
}
