use crate::fly::panel::defaults::scope_async;
use crate::fly::panel::{PanelDefaults, PanelTableDensity};
use crate::fly::parts::{FlyTable, merge_schema_states};
use crate::fly::{BulkItemFailure, BulkReport, OperationAction, ResourceError};
use crate::sdui::actions::modal_open_field;
use crate::sdui::table::{
    FilterOption, FilterTabs, MemoryRecords, RecordError, RecordPage, RecordSource, SelectFilter,
    SortDirection, Table, TableDensity, TableQuery, TableTab, TextColumn,
};
use crate::sdui::{
    Button, ComponentEvent, Effect, EventCtx, LiveComponent, LiveResult, LivecellRuntime, MountCtx,
    RenderCtx, RenderSsr, RenderSsrExt, SchemaRender, Viewer,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn seed_records(prefix: &str, count: usize) -> Arc<MemoryRecords> {
    let rows = (1..=count).map(|idx| {
        json!({
            "id": idx.to_string(),
            "name": format!("{prefix}-{idx:02}"),
        })
    });
    Arc::new(MemoryRecords::new(rows))
}

struct PreviewTablePage {
    table: FlyTable,
    source_slot: Option<Arc<Mutex<Arc<MemoryRecords>>>>,
}

impl LiveComponent for PreviewTablePage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        if let Some(slot) = &self.source_slot {
            self.table.set_source(slot.lock().unwrap().clone());
        }
        self.table.mount(ctx).await.map_err(crate::LiveError::from)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target == "switch_source" {
            let fresh = seed_records("br", 3);
            if let Some(slot) = &self.source_slot {
                *slot.lock().unwrap() = fresh.clone();
            }
            self.table
                .reload_with_source(fresh, ctx)
                .await
                .map_err(crate::LiveError::from)?;
            return Ok(());
        }
        let _ = self.table.handle_event(&event, ctx).await;
        Ok(())
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        (
            ctx.render(Button::make("Switch").action("switch_source")),
            self.table.render(ctx),
        )
    }

    fn schema_state(&self) -> Value {
        self.table.schema_state()
    }
}

#[tokio::test]
async fn fly_table_inherits_panel_defaults_paginates_syncs_url_and_reloads_source() {
    let source_slot = Arc::new(Mutex::new(seed_records("in", 25)));
    let runtime = LivecellRuntime::default();
    let slot = source_slot.clone();
    runtime
        .page("/demo-rtp", move || PreviewTablePage {
            table: FlyTable::new("preview", slot.lock().unwrap().clone(), |state| {
                Table::make(state).column(TextColumn::make("name").label("Name").sortable())
            })
            .default_sort("name", SortDirection::Ascending)
            .empty_heading("暂无预览数据")
            .empty_description("调整规则后将在此展示模拟结果"),
            source_slot: Some(slot.clone()),
        })
        .unwrap();

    let defaults = PanelDefaults::new()
        .table_density(PanelTableDensity::Compact)
        .per_page(10);
    scope_async(defaults, async {
        let mut page = runtime
            .test("/demo-rtp?market=in", Viewer::anonymous())
            .await
            .unwrap();
        // 继承 PanelDefaults：per_page=10 且保留其他 query 参数 market=in。
        page.assert_see("in-01")
            .assert_see("in-10")
            .assert_dont_see("in-11");

        // 只有一列，列设置用不上，工具条不为它单独占一行。
        page.assert_dont_see("kxed-table-column-toggle");

        // 翻到第 2 页：同步更新 URL 并保留 market=in。
        let next_page = page
            .set("field:$table.preview.page", 2)
            .sync()
            .await
            .unwrap();
        assert!(next_page.effects.iter().any(|ef| matches!(
            ef,
            Effect::Navigate { url, .. } if url.contains("market=in") && url.contains("preview_page=2")
        )));
        page.assert_see("in-11").assert_dont_see("in-01");

        // 切换数据源并重载：旧分页越界自动回落第 1 页并回写 URL（清除越界 preview_page=2）。
        let switched = page.call("switch_source", []).await.unwrap();
        assert!(switched.error.is_none());
        assert!(switched.effects.iter().any(|ef| matches!(
            ef,
            Effect::Navigate { url, .. } if url == "/demo-rtp?market=in"
        )));
        page.assert_see("br-01")
            .assert_see("br-03")
            .assert_dont_see("in-11");
    })
    .await;
}

#[tokio::test]
async fn fly_table_renders_custom_empty_state_and_merges_schema_states() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/empty", || PreviewTablePage {
            table: FlyTable::new("empty", Arc::new(MemoryRecords::new([])), |state| {
                Table::make(state).column(TextColumn::make("name").label("Name"))
            })
            .empty_heading("暂无数据")
            .empty_description("请先配置规则")
            .without_url_sync(),
            source_slot: None,
        })
        .unwrap();

    let defaults = PanelDefaults::new().table_density(PanelTableDensity::Compact);
    scope_async(defaults, async {
        let mut page = runtime.test("/empty", Viewer::anonymous()).await.unwrap();
        page.assert_see("暂无数据").assert_see("请先配置规则");
        // 关闭 URL 同步时原地切换数据源并重载，不触发导航。
        let switched = page.call("switch_source", []).await.unwrap();
        assert!(switched.error.is_none());
        assert!(
            !switched
                .effects
                .iter()
                .any(|ef| matches!(ef, Effect::Navigate { .. }))
        );
        page.assert_see("br-01").assert_see("br-03");
    })
    .await;

    let merged = merge_schema_states([
        json!({ "title": "A", "$async_options": { "a": [1] } }),
        json!({ "other": { "k": 2 }, "$async_options": { "other.b": [2] } }),
        json!({ "$async_filter_options": { "f": [3] } }),
        Value::Null,
    ]);
    assert_eq!(merged["title"], json!("A"));
    assert_eq!(merged["other"]["k"], json!(2));
    assert_eq!(merged["$async_options"]["a"], json!([1]));
    assert_eq!(merged["$async_options"]["other.b"], json!([2]));
    assert_eq!(merged["$async_filter_options"]["f"], json!([3]));
    assert_eq!(
        PanelTableDensity::Compact.to_table_density(),
        TableDensity::Small
    );
    assert!(
        !FlyTable::new("t", Arc::new(MemoryRecords::new([])), Table::make)
            .render(RenderCtx::new("test", 0))
            .render_to_string()
            .is_empty()
    );
}

#[test]
fn fly_table_heading_titles_the_table_and_is_absent_by_default() {
    let render = |table: FlyTable| table.render(RenderCtx::new("test", 0)).render_to_string();
    let table = || {
        FlyTable::new("rates", Arc::new(MemoryRecords::new([])), |state| {
            Table::make(state).column(TextColumn::make("name").label("Name"))
        })
    };

    let titled = render(table().heading("费率"));
    let heading = titled
        .find("class=\"kxed-table-heading\"")
        .expect("heading renders");
    assert!(
        titled[heading..].contains("kxed-table-heading-icon"),
        "{titled}"
    );
    assert!(titled[heading..].contains("费率"), "{titled}");
    assert!(!render(table()).contains("kxed-table-heading"));
    assert!(!render(table().heading("")).contains("kxed-table-heading"));
}

/// 没有标题时页签占标题带的标题位置；有标题，或标题带与白面板之间隔着筛选时，页签在白面板里。
#[test]
fn fly_table_tabs_take_the_heading_place_unless_a_heading_or_filters_sit_there() {
    let render = |build: fn(Table) -> Table, heading: &'static str| {
        let table = FlyTable::new("ranks", Arc::new(MemoryRecords::new([])), move |state| {
            build(Table::make(state).column(TextColumn::make("name").label("Name")))
        })
        .filter_tabs(FilterTabs::make([
            TableTab::make("rate", "Rates").badge_count(30),
            TableTab::make("jackpot", "Jackpots"),
        ]))
        .heading(heading);
        crate::fly::strip_kx_anchors(&table.render(RenderCtx::new("test", 0)).render_to_string())
    };
    let order = |html: &str, needles: &[&str]| {
        let found: Vec<usize> = needles
            .iter()
            .map(|needle| {
                html.find(needle)
                    .unwrap_or_else(|| panic!("{needle}: {html}"))
            })
            .collect();
        assert!(found.is_sorted(), "{needles:?}: {html}");
    };

    let band = render(|table| table.refreshable(), "");
    order(
        &band,
        &[
            "class=\"kxed-table-toolbar\"",
            "class=\"kxed-table-toolbar-tabs\"",
            "class=\"kxed-tab-list\"",
            "<span class=\"kxed-badge\" data-variant=\"light\">30</span>",
            "class=\"kxed-table-toolbar-options\"",
            "class=\"kxed-table-panel\"",
        ],
    );
    assert!(!band.contains("kxed-table-tabs"), "{band}");

    let filtered = |table: Table| {
        table.filter(SelectFilter::make("region").options([FilterOption::plain("us")]))
    };
    for html in [render(|table| table, "Reports"), render(filtered, "")] {
        order(
            &html,
            &["class=\"kxed-table-panel\"", "class=\"kxed-table-tabs\""],
        );
        assert!(!html.contains("kxed-table-toolbar-tabs"), "{html}");
    }
}

struct SharedRows(Arc<Mutex<Vec<Value>>>);

impl RecordSource for SharedRows {
    async fn load(&self, query: &TableQuery) -> Result<RecordPage, RecordError> {
        let rows = self.0.lock().unwrap().clone();
        MemoryRecords::new(rows).load(query).await
    }
}

/// 自定义页的表格与 Fly 列表页同一套收尾：确认框关闭、重新取数，只勾着没成功的行。
#[tokio::test]
async fn fly_table_closes_the_dialog_and_reloads_after_a_partly_failed_bulk_action() {
    let rows = Arc::new(Mutex::new(vec![
        json!({"id": "1", "name": "first"}),
        json!({"id": "2", "name": "locked"}),
    ]));
    let runtime = LivecellRuntime::default();
    let source = rows.clone();
    runtime
        .page("/queue", move || {
            let rows = source.clone();
            let purge = OperationAction::<String>::bulk("purge")
                .configure(|action| action.label("Purge").requires_confirmation())
                .handler(move |_| {
                    let rows = rows.clone();
                    Box::pin(async move {
                        rows.lock().unwrap().retain(|row| row["id"] != "1");
                        let failed = BulkItemFailure::new("2", Some("Row is locked".to_owned()));
                        Err(ResourceError::failed("Partly purged")
                            .with_bulk_report(BulkReport::partial(1, vec![failed], 0)))
                    })
                });
            PreviewTablePage {
                table: FlyTable::new("queue", SharedRows(source.clone()), |state| {
                    Table::make(state).column(TextColumn::make("name").label("Name"))
                })
                .actions(vec![purge.into()]),
                source_slot: None,
            }
        })
        .unwrap();
    let mut page = runtime
        .test("/queue", Viewer::authenticated("ops"))
        .await
        .unwrap();
    let open = modal_open_field("fly-action:queue:purge");
    page.set("field:$table.queue.selected", json!(["1", "2"]))
        .set(format!("field:{open}"), true)
        .sync()
        .await
        .unwrap();
    page.assert_see("role=\"dialog\"");

    page.submit("fly_action:queue:purge").await.unwrap();
    page.assert_no_errors()
        .assert_dont_see("role=\"dialog\"")
        .assert_dont_see("first")
        .assert_see("locked")
        .assert_see("1 selected");
}

#[tokio::test]
async fn fly_table_without_pagination_shows_every_row_and_no_pager() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/all", || PreviewTablePage {
            table: FlyTable::new("all", seed_records("in", 30), |state| {
                Table::make(state).column(TextColumn::make("name").label("Name"))
            })
            .without_pagination(),
            source_slot: None,
        })
        .unwrap();

    // Panel 的每页条数不覆盖关掉分页的表。
    scope_async(PanelDefaults::new().per_page(10), async {
        let page = runtime.test("/all", Viewer::anonymous()).await.unwrap();
        page.assert_see("in-01")
            .assert_see("in-30")
            .assert_dont_see("kxed-table-pagination")
            .assert_dont_see("kxed-table-column-toggle");
    })
    .await;
}
