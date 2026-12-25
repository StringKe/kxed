//! 场景 3：自由组合 `PageContract` 页面（工具/检索页、纯只读页、`PageGrid`、权限隐藏、403/503 与事件/查询撤销）。

use super::admin_panel;
use crate::fly::dashboard::TableWidget;
use crate::fly::pages::{PageBody, PageContract, PageGrid, PageState};
use crate::fly::parts::{FlyForm, FlyFormRender, FlyTable, PageTabItem, PageTabs};
use crate::fly::{ResourceAction, ResourceError, ResourceErrorKind};
use crate::sdui::panel::{HelpAction, HelpCallout};
use crate::sdui::table::{MemoryRecords, Table, TableQuery, TextColumn};
use crate::sdui::{
    Alert, Badge, ChartKind, ChartSeries, ChartWidget, Color, ComponentEvent, EventCtx, Infolist,
    LiveResult, LivecellRuntime, MountCtx, PageLanguage, QueryCtx, Schema, SchemaNode, Select,
    SelectOption, Stat, TextEntry, TextInput, Viewer,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone)]
struct WorkbenchGate {
    allowed: Arc<AtomicBool>,
    retryable_err: Arc<AtomicBool>,
    query_calls: Arc<AtomicUsize>,
}

impl WorkbenchGate {
    fn open() -> Self {
        Self {
            allowed: Arc::new(AtomicBool::new(true)),
            retryable_err: Arc::new(AtomicBool::new(false)),
            query_calls: Arc::new(AtomicUsize::new(0)),
        }
    }
}

struct LookupToolPage {
    gate: WorkbenchGate,
    tabs: PageTabs,
    search: FlyForm,
    results: FlyTable,
    computed: Option<String>,
    live_events: Arc<AtomicUsize>,
    header_runs: Arc<AtomicUsize>,
}

impl LookupToolPage {
    fn new(
        gate: WorkbenchGate,
        live_events: Arc<AtomicUsize>,
        header_runs: Arc<AtomicUsize>,
    ) -> Self {
        let live_counter = live_events.clone();
        let search = FlyForm::scoped("lookup")
            .without_confirm_leave()
            .without_success_notification()
            .on_change("algorithm", move |_, _| {
                live_counter.fetch_add(1, Ordering::SeqCst);
            });
        let tabs = PageTabs::new([
            PageTabItem::new("lookup", "批量检索"),
            PageTabItem::new("overview", "指标栅格"),
        ]);
        let results = FlyTable::new("hits", Self::records_for(""), |state| {
            Table::make(state)
                .column(TextColumn::make("member").label("会员"))
                .column(TextColumn::make("tag").label("标签"))
        })
        .defaults(TableQuery::new().with_per_page(2));
        Self {
            gate,
            tabs,
            search,
            results,
            computed: None,
            live_events,
            header_runs,
        }
    }

    fn records_for(keyword: &str) -> Arc<MemoryRecords> {
        let all = [
            ("m-1", "alice", "vip"),
            ("m-2", "charlie", "std"),
            ("m-3", "alina", "vip"),
        ];
        let matched = all
            .into_iter()
            .filter(|(_, name, _)| keyword.is_empty() || name.contains(keyword));
        Arc::new(MemoryRecords::new(matched.map(
            |(id, name, tag)| json!({ "id": id, "member": name, "tag": tag }),
        )))
    }

    fn search_schema() -> Schema {
        Schema::new()
            .component(TextInput::make("keyword").label("关键词"))
            .component(
                Select::make("algorithm")
                    .label("算法")
                    .live()
                    .options_async(|_| async {
                        Ok(vec![
                            SelectOption::new("sha256", "HMAC-SHA256"),
                            SelectOption::new("sha512", "HMAC-SHA512"),
                        ])
                    }),
            )
    }
}

impl PageContract for LookupToolPage {
    fn route() -> &'static str {
        "lookup-tool"
    }

    fn localized_label(_page: &impl PageLanguage) -> String {
        "会员检索与签名工具".to_owned()
    }

    fn header_status(&self, _ctx: &crate::sdui::RenderCtx<'_>) -> Option<SchemaNode> {
        Some(SchemaNode::component(
            Badge::make("工具态").color(Color::Info),
        ))
    }

    fn header_meta(&self, _page: &impl PageLanguage) -> Vec<String> {
        vec![
            "更新时间 2026-12-23 01:49".to_owned(),
            "更新人 <张三>".to_owned(),
        ]
    }

    fn help_action(&self, _page: &impl PageLanguage) -> Option<HelpAction> {
        Some(
            HelpAction::make("工具说明")
                .callout(HelpCallout::make("免离开拦截", "调试工具表单不阻断离开")),
        )
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::page("ping")
                .configure(|a| a.label("健康探测"))
                .success_notification("探测成功"),
        ]
    }

    async fn allows(&self, _viewer: &Viewer) -> Result<bool, ResourceError> {
        if self.gate.retryable_err.load(Ordering::SeqCst) {
            return Err(ResourceError::operation(ResourceErrorKind::Failed));
        }
        Ok(self.gate.allowed.load(Ordering::SeqCst))
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> Result<(), ResourceError> {
        self.tabs.sync_mount(ctx);
        let schema = Self::search_schema();
        self.search
            .load(
                ctx,
                &schema,
                json!({ "keyword": "", "algorithm": "sha256" }),
            )
            .await?;
        self.results.mount(ctx).await
    }

    async fn run_action(
        &mut self,
        action: &str,
        _data: &Value,
        _ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if action == "ping" {
            self.header_runs.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    async fn event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if self.tabs.handle_event(&event, ctx).is_some() {
            return Ok(());
        }
        if self.search.handle_event(&event, ctx).is_some() {
            return Ok(());
        }
        if self.search.is_submit_event(&event) {
            let schema = Self::search_schema();
            if let Ok(data) = self.search.prepare_submit_schema(&schema, ctx) {
                let kw = data
                    .get("keyword")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let algo = data
                    .get("algorithm")
                    .and_then(Value::as_str)
                    .unwrap_or("sha256");
                self.computed = Some(format!("sig:{algo}:{kw}"));
                self.results
                    .reload_with_source(Self::records_for(&kw), ctx)
                    .await?;
            }
            return Ok(());
        }
        let _ = self.results.handle_event(&event, ctx).await;
        Ok(())
    }

    async fn query(&self, _event: ComponentEvent, ctx: &mut QueryCtx<'_>) -> LiveResult {
        self.gate.query_calls.fetch_add(1, Ordering::SeqCst);
        ctx.return_value(json!({ "ok": true }));
        Ok(())
    }

    fn schema_state(&self, state: &mut PageState) {
        state.form(&self.search).table(&self.results);
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.tabs(&self.tabs)
            .alert(Alert::info("本工具不会写入生产数据"))
            .form(
                &self.search,
                Self::search_schema(),
                FlyFormRender::new().submit_label("计算签名并检索"),
            )
            .when(self.computed.is_some(), |b| {
                let sig = self.computed.clone().unwrap_or_default();
                b.infolist(
                    Infolist::make(json!({ "sig": sig }))
                        .entry(TextEntry::make("sig").label("计算结果")),
                );
            })
            .grid(
                PageGrid::new()
                    .stat(Stat::number("在线节点", 4.0))
                    .span(4)
                    .chart(
                        ChartWidget::make(ChartKind::Line)
                            .heading("吞吐趋势")
                            .labels(["00:00", "01:00"])
                            .series(ChartSeries::new("QPS", [12.0, 24.0])),
                    )
                    .span(8)
                    .table(
                        TableWidget::make("节点分布")
                            .column("region", "区域")
                            .rows([json!({ "region": "APAC" })]),
                    ),
            )
            .table(&self.results);
    }

    fn clear_state(&mut self) {
        self.search.clear();
        self.results.clear();
        self.computed = None;
        let _ = self.live_events.load(Ordering::Relaxed);
    }
}

struct ReadOnlyDomainsPage {
    table: FlyTable,
}

impl ReadOnlyDomainsPage {
    fn new() -> Self {
        let records = MemoryRecords::new([json!({
            "id": "d-1",
            "domain": "api.example.com",
            "status": "verified",
        })]);
        Self {
            table: FlyTable::new("domains", records, |state| {
                Table::make(state)
                    .column(TextColumn::make("domain").label("域名"))
                    .column(TextColumn::make("status").label("状态"))
            }),
        }
    }
}

impl PageContract for ReadOnlyDomainsPage {
    fn route() -> &'static str {
        "domains"
    }

    fn localized_label(_page: &impl PageLanguage) -> String {
        "域名配置".to_owned()
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> Result<(), ResourceError> {
        self.table.mount(ctx).await
    }

    fn schema_state(&self, state: &mut PageState) {
        state.table(&self.table);
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.infolist(
            Infolist::make(json!({ "cname": "edge.kxed.test" }))
                .entry(TextEntry::make("cname").label("全局 CNAME")),
        )
        .table(&self.table);
    }
}

#[tokio::test]
async fn composed_tool_page_merges_state_routes_events_and_enforces_revocation() {
    let runtime = LivecellRuntime::default();
    let gate = WorkbenchGate::open();
    let live_events = Arc::new(AtomicUsize::new(0));
    let header_runs = Arc::new(AtomicUsize::new(0));

    let g = gate.clone();
    let live = live_events.clone();
    let runs = header_runs.clone();
    admin_panel()
        .fly_page(move || LookupToolPage::new(g.clone(), live.clone(), runs.clone()))
        .clear_on_forbidden_event()
        .fly_page(ReadOnlyDomainsPage::new)
        .register(&runtime)
        .expect("register composed pages");

    // 1. 纯只读页（Infolist + FlyTable，无表单）正常展示且侧栏包含可访问的工具页。
    let domains = runtime
        .test("/admin/domains", Viewer::authenticated("alice"))
        .await
        .expect("mount domains");
    let domains_html = domains.html().to_owned();
    assert!(domains_html.contains("edge.kxed.test"), "{domains_html}");
    assert!(domains_html.contains("api.example.com"), "{domains_html}");
    assert!(
        domains_html.contains("会员检索与签名工具"),
        "{domains_html}"
    );

    // 2. 自由组合工具页：状态合并、.live() 回调、不带离开确认、计算结果、PageGrid、分页与页头动作。
    let mut tool = runtime
        .test("/admin/lookup-tool", Viewer::authenticated("alice"))
        .await
        .expect("mount tool");
    let html = tool.html().to_owned();
    assert!(html.contains("工具态"), "{html}");
    assert!(html.contains("工具说明"), "{html}");
    // 次要信息排在标题区之后、动作按钮之前，每条一个 span，文字经转义。
    let plain = crate::fly::strip_kx_anchors(&html);
    let meta = plain.find("<p class=\"kxed-resource-page-meta\"><span>更新时间 2026-12-23 01:49</span><span>更新人 &lt;张三&gt;</span></p>");
    let headings = plain.find("kxed-resource-page-headings");
    let actions = plain.find("class=\"kxed-resource-page-actions\"");
    assert!(
        meta.is_some() && headings < meta && meta < actions,
        "{plain}"
    );
    assert!(html.contains("HMAC-SHA256"), "{html}");
    assert!(html.contains("data-kxed-page-grid=\"true\""), "{html}");
    assert!(html.contains("--kxed-span:4"), "{html}");
    assert!(html.contains("--kxed-span:8"), "{html}");
    assert!(!html.contains("grid-column:span"), "{html}");
    assert!(html.contains("在线节点"), "{html}");
    assert!(html.contains("吞吐趋势"), "{html}");
    assert!(html.contains("APAC"), "{html}");
    assert!(!html.contains("data-livecell-confirm-leave"), "{html}");

    // scoped 表单字段更新触发 .live() on_change 回调。
    tool.set("field:lookup.algorithm", "sha512")
        .sync()
        .await
        .unwrap();
    assert_eq!(live_events.load(Ordering::SeqCst), 1);

    // 提交工具表单：更新下方计算结果卡片并按关键词过滤 FlyTable。
    tool.set("field:lookup.keyword", "al")
        .submit("$form.lookup.save")
        .await
        .unwrap();
    let after = tool.html().to_owned();
    assert!(after.contains("sig:sha512:al"), "{after}");
    assert!(after.contains("alice"), "{after}");
    assert!(after.contains("alina"), "{after}");
    assert!(!after.contains("charlie"), "{after}");

    // 页头动作与只读查询正常工作。
    tool.call("$resource.action.ping", []).await.unwrap();
    assert_eq!(header_runs.load(Ordering::SeqCst), 1);
    let q = tool.query("check", []).await.unwrap();
    assert_eq!(q.returns, [json!({ "ok": true })]);
    assert_eq!(gate.query_calls.load(Ordering::SeqCst), 1);

    // 3. 权限撤销：侧栏隐藏 + 已打开页事件拒权清空并返 403 + query 拦截 + 直接挂载 403。
    gate.allowed.store(false, Ordering::SeqCst);
    let nav_check = runtime
        .test("/admin/domains", Viewer::authenticated("alice"))
        .await
        .expect("mount domains after revoke");
    assert!(
        !nav_check.html().contains("会员检索与签名工具"),
        "revoked fly_page must disappear from sidebar navigation"
    );

    let denied_query = tool.query("check", []).await;
    assert!(denied_query.is_err(), "revoked query must fail closed");
    assert_eq!(gate.query_calls.load(Ordering::SeqCst), 1);

    let denied_event = tool.call("$resource.action.ping", []).await.unwrap();
    assert_eq!(
        denied_event.error.as_ref().unwrap().code,
        "component_forbidden"
    );
    let rendered = serde_json::to_string(&denied_event.effects).unwrap();
    assert!(!rendered.contains("sig:sha512:al"), "{rendered}");
    assert!(rendered.contains("data-status=\\\"403\\\""), "{rendered}");

    let direct_403 = runtime
        .test("/admin/lookup-tool", Viewer::authenticated("alice"))
        .await
        .expect("mount renders standardized 403 result view");
    assert!(direct_403.html().contains("data-status=\"403\""));

    // 4. 权限后端可重试异常：导航挂载返回 503。
    gate.retryable_err.store(true, Ordering::SeqCst);
    let err_503 = runtime
        .mount("/admin/lookup-tool", None, Viewer::authenticated("alice"))
        .await;
    assert!(
        err_503.is_err(),
        "retryable navigation/access error must surface 503"
    );
}
