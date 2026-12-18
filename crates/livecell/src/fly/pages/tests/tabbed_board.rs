//! 场景 2：多维度 Tab 配置表单 + 页头 Popconfirm/Modal 动作 + 底部附属预览表 `FlyTable`
//! （类 `/demo-rtp`、`/demo-wins`、`PushSettings`），覆盖 URL query 同步、单维度隐藏、表单与表格同步重载及 Cluster 注册。

use super::admin_panel;
use crate::fly::pages::{PageBody, PageContract, PageState};
use crate::fly::panel::Cluster;
use crate::fly::parts::{FlyForm, FlyFormRender, FlyTable, PageTabItem, PageTabs};
use crate::fly::{ResourceAction, ResourceError};
use crate::hooks::{PageHook, RenderHookSlot};
use crate::sdui::table::{MemoryRecords, Table, TableQuery, TextColumn};
use crate::sdui::{
    icons, Color, ComponentEvent, EventCtx, LivecellRuntime, Modal, MountCtx, NumberInput,
    PageLanguage, PreEscaped, RouteSkeleton, Schema, Section, TextInput, Viewer,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct MarketRule {
    max_rtp: i64,
    batch_seq: i64,
    lock_version: i64,
}

#[derive(Clone)]
struct DemoBoardStore {
    rules: Arc<Mutex<BTreeMap<String, MarketRule>>>,
}

impl DemoBoardStore {
    fn new(markets: &[(&str, i64)]) -> Self {
        let mut map = BTreeMap::new();
        for (slug, max_rtp) in markets {
            map.insert(
                (*slug).to_owned(),
                MarketRule {
                    max_rtp: *max_rtp,
                    batch_seq: 1,
                    lock_version: 1,
                },
            );
        }
        Self {
            rules: Arc::new(Mutex::new(map)),
        }
    }

    fn rule_json(&self, market: &str) -> Value {
        let map = self.rules.lock().unwrap();
        let rule = map.get(market).expect("market exists");
        json!({
            "max_rtp": rule.max_rtp,
            "batch_seq": rule.batch_seq,
            "lock_version": rule.lock_version,
        })
    }

    fn preview_source(&self, market: &str) -> Arc<MemoryRecords> {
        let map = self.rules.lock().unwrap();
        let rule = map.get(market).expect("market exists");
        let records = (1..=15).map(|idx| {
            json!({
                "id": format!("{market}-{idx}"),
                "player": format!("{market}_player_{idx}_b{}", rule.batch_seq),
                "rtp": format!("{}%", rule.max_rtp - (idx % 5)),
            })
        });
        Arc::new(MemoryRecords::new(records))
    }

    fn save(&self, market: &str, data: &Value) -> Result<Value, ResourceError> {
        let max_rtp = data
            .get("max_rtp")
            .and_then(Value::as_i64)
            .ok_or_else(|| ResourceError::validation("max_rtp", "请输入整数"))?;
        let mut map = self.rules.lock().unwrap();
        let rule = map.get_mut(market).expect("market exists");
        rule.max_rtp = max_rtp;
        rule.lock_version += 1;
        Ok(json!({
            "max_rtp": rule.max_rtp,
            "batch_seq": rule.batch_seq,
            "lock_version": rule.lock_version,
        }))
    }

    fn refresh_batch(&self, market: &str, note: Option<&str>) -> Result<(), ResourceError> {
        if note == Some("bad-note") {
            return Err(ResourceError::validation("reason", "原因不允许为 bad-note"));
        }
        let mut map = self.rules.lock().unwrap();
        let rule = map.get_mut(market).expect("market exists");
        rule.batch_seq += 1;
        Ok(())
    }
}

struct DemoRtpPage {
    store: DemoBoardStore,
    tabs: PageTabs,
    form: FlyForm,
    preview: FlyTable,
}

impl DemoRtpPage {
    fn new(store: DemoBoardStore, markets: Vec<(&'static str, &'static str)>) -> Self {
        let items = markets
            .into_iter()
            .map(|(slug, label)| PageTabItem::new(slug, label));
        let tabs = PageTabs::new(items)
            .query_key("market")
            .without_single_tab_bar()
            .reset_query_keys(["preview_page"]);
        let preview = FlyTable::new("preview", MemoryRecords::new([]), |state| {
            Table::make(state)
                .column(TextColumn::make("player").label("玩家"))
                .column(TextColumn::make("rtp").label("返奖率"))
        })
        .defaults(TableQuery::new().with_per_page(5));
        Self {
            store,
            tabs,
            form: FlyForm::new().version_field("lock_version"),
            preview,
        }
    }

    fn schema() -> Schema {
        Schema::new().component(
            Section::make("模拟榜单规则").schema(
                Schema::new().component(
                    NumberInput::make("max_rtp")
                        .label("最高模拟返奖率")
                        .integer()
                        .min("10")
                        .max("1000")
                        .required(),
                ),
            ),
        )
    }

    fn active_market(&self) -> String {
        self.tabs.active_slug().unwrap_or("in").to_owned()
    }
}

impl PageContract for DemoRtpPage {
    fn route() -> &'static str {
        "demo-rtp"
    }

    fn localized_label(_page: &impl PageLanguage) -> String {
        "玩家返奖率榜单".to_owned()
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(icons::bar_chart())
    }

    fn skeleton() -> Option<RouteSkeleton> {
        Some(RouteSkeleton::TabbedForm)
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::page("refresh")
                .configure(|a| a.label("立即刷新"))
                .popconfirm("立即刷新当前市场的演示数据？")
                .confirm_color(Color::Primary)
                .success_notification("已刷新演示数据"),
            ResourceAction::page("reset_with_reason")
                .configure(|a| {
                    a.label("带原因重置").modal(
                        Modal::make("带原因重置")
                            .schema(
                                Schema::new().component(
                                    TextInput::make("reason").label("重置原因").required(),
                                ),
                            )
                            .submit_label("确认重置"),
                    )
                })
                .success_notification("已重置批次"),
        ]
    }

    async fn authorize_action(&self, viewer: &Viewer, action: &str) -> Result<bool, ResourceError> {
        Ok(match action {
            "refresh" | "reset_with_reason" => viewer.subject() == Some("publisher"),
            _ => false,
        })
    }

    async fn run_action(
        &mut self,
        action: &str,
        data: &Value,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        let market = self.active_market();
        let note = (action == "reset_with_reason")
            .then(|| data.get("reason").and_then(Value::as_str))
            .flatten();
        self.store.refresh_batch(&market, note)?;
        let fresh = self.store.rule_json(&market);
        self.form.reload(ctx, &Self::schema(), fresh).await?;
        let source = self.store.preview_source(&market);
        self.preview.reload_with_source(source, ctx).await?;
        Ok(())
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> Result<(), ResourceError> {
        self.tabs.sync_mount(ctx);
        let market = self.active_market();
        let initial = self.store.rule_json(&market);
        self.form.load(ctx, &Self::schema(), initial).await?;
        self.preview.set_source(self.store.preview_source(&market));
        self.preview.mount(ctx).await
    }

    async fn event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if let Some(slug) = self.tabs.handle_event(&event, ctx) {
            let fresh = self.store.rule_json(&slug);
            self.form.reload(ctx, &Self::schema(), fresh).await?;
            self.preview
                .reload_with_source(self.store.preview_source(&slug), ctx)
                .await?;
            return Ok(());
        }
        if self.form.handle_event(&event, ctx).is_some() {
            return Ok(());
        }
        if self.form.is_submit_event(&event) {
            let market = self.active_market();
            let store = self.store.clone();
            let _ = self
                .form
                .submit_with(&Self::schema(), ctx, |data| async move {
                    store.save(&market, &data)
                })
                .await;
            self.preview
                .reload_with_source(self.store.preview_source(&self.active_market()), ctx)
                .await?;
            return Ok(());
        }
        if self.preview.handle_event(&event, ctx).await.is_applied() {
            return Ok(());
        }
        Ok(())
    }

    fn schema_state(&self, state: &mut PageState) {
        state.form(&self.form).table(&self.preview);
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.tabs(&self.tabs)
            .form(&self.form, Self::schema(), FlyFormRender::new())
            .table(&self.preview);
    }

    fn clear_state(&mut self) {
        self.form.clear();
        self.preview.clear();
    }
}

#[tokio::test]
async fn tabbed_board_syncs_url_form_header_actions_modal_and_preview_table_in_cluster() {
    let runtime = LivecellRuntime::default();
    let store = DemoBoardStore::new(&[("in", 98), ("br", 120)]);
    let store_cluster = store.clone();
    admin_panel()
        .with_render_hook(RenderHookSlot::Page(PageHook::PageStart), |_, sink| {
            sink.buf.push_static("FLY_PAGE_START_ONCE");
        })
        .cluster(Cluster::new("demo", "演示配置").fly_page(move || {
            DemoRtpPage::new(store_cluster.clone(), vec![("in", "印度"), ("br", "巴西")])
        }))
        .register(&runtime)
        .expect("register cluster demo-rtp");

    // 默认进入印度市场，验证 has_inner_page = true 不重复触发 PageHook::PageStart。
    let mut page = runtime
        .test("/admin/demo/demo-rtp", Viewer::authenticated("publisher"))
        .await
        .expect("mount demo-rtp");
    let html = page.html().to_owned();
    assert_eq!(html.matches("FLY_PAGE_START_ONCE").count(), 1, "{html}");
    assert!(html.contains("data-kxed-page-tabs=\"market\""), "{html}");
    assert!(html.contains("data-kxed-page-tab=\"in\""), "{html}");
    assert!(html.contains("data-kxed-page-tab=\"br\""), "{html}");
    assert!(html.contains("in_player_1_b1"), "{html}");
    assert!(!html.contains("in_player_6_b1"), "{html}");
    assert!(html.contains("立即刷新"), "{html}");
    assert!(html.contains("带原因重置"), "{html}");

    // 底部预览表翻到第 2 页。
    page.set("field:$table.preview.page", 2)
        .sync()
        .await
        .unwrap();
    assert!(page.html().contains("in_player_6_b1"), "{}", page.html());

    // 点击页头 Popconfirm「立即刷新」：批次递增，表单与预览表同步重载。
    page.call("$resource.action.refresh", []).await.unwrap();
    assert!(page.html().contains("in_player_6_b2"), "{}", page.html());

    // 页头 Modal 动作：先触发字段错落回 Modal，再传合法原因执行成功。
    let reason_path = crate::sdui::modal_field("$resource.action.reset_with_reason", "reason");
    let bad_reply = page
        .set(format!("field:{reason_path}"), "bad-note")
        .submit("$resource.action.reset_with_reason")
        .await
        .unwrap();
    assert!(
        bad_reply.effects.iter().any(|ef| matches!(
            ef,
            crate::Effect::Validation { errors } if errors.to_string().contains("原因不允许为 bad-note")
        )),
        "modal field error should surface in Effect::Validation: {:?}",
        bad_reply.effects
    );
    page.set(format!("field:{reason_path}"), "manual sync")
        .submit("$resource.action.reset_with_reason")
        .await
        .unwrap();
    assert!(page.html().contains("in_player_6_b3"), "{}", page.html());

    // 通过 URL query 切换到巴西市场：表单值与预览表数据均切为巴西。
    let br_page = runtime
        .test(
            "/admin/demo/demo-rtp?market=br",
            Viewer::authenticated("publisher"),
        )
        .await
        .expect("mount br market");
    let br_html = br_page.html().to_owned();
    assert!(br_html.contains("br_player_1_b1"), "{br_html}");
    assert!(br_html.contains("120"), "{br_html}");
}

#[tokio::test]
async fn single_market_hides_page_tabs_automatically() {
    let runtime = LivecellRuntime::default();
    let store = DemoBoardStore::new(&[("in", 98)]);
    admin_panel()
        .fly_page(move || DemoRtpPage::new(store.clone(), vec![("in", "印度")]))
        .register(&runtime)
        .expect("register single-market demo-rtp");

    let page = runtime
        .test("/admin/demo-rtp", Viewer::authenticated("publisher"))
        .await
        .expect("mount single-market");
    assert!(
        !page.html().contains("data-kxed-page-tabs"),
        "hide_when_single must hide tab bar when only 1 tab exists"
    );
    assert!(page.html().contains("in_player_1_b1"));
}
