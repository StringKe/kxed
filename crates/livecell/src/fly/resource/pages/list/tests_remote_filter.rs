//! 远程搜索的下拉筛选：网址带入的值有名称，搜索与翻页只换选项不重新取列表，清除后回到全部。

use super::ListPage;
use crate::fly::parts::FlyTable;
use crate::fly::resource::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::schema::Schema;
use crate::sdui::table::{
    FilterBar, FilterOption, MemoryRecords, RecordPage, RecordSource, SelectFilter, Table,
    TableQuery, TableState,
};
use crate::sdui::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellRuntime, MountCtx,
    RemoteOptionsPage, RemoteOptionsQuery, RenderCtx, RenderSsr, SelectOption, TextColumn, Viewer,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

type Queries = Arc<Mutex<Vec<RemoteOptionsQuery>>>;

/// 站点 `s1` 到 `s5`，名称 `Site 1` 到 `Site 5`，每页 2 条；没有搜索词的第一页附带已选值。
fn site_filter(queries: &Queries) -> SelectFilter {
    let queries = queries.clone();
    SelectFilter::make("site")
        .label("站点")
        .remote_options(move |query: RemoteOptionsQuery| {
            queries.lock().unwrap().push(query.clone());
            async move {
                let label = |index: usize| format!("Site {index}");
                let found: Vec<_> = (1..=5)
                    .filter(|index| label(*index).contains(&query.search))
                    .collect();
                let start = (query.page as usize - 1) * 2;
                let mut rows: Vec<_> = found.iter().skip(start).take(2).copied().collect();
                if query.search.is_empty() && query.page == 1 {
                    let selected = |index: &usize| query.selected.contains(&format!("s{index}"));
                    let missing: Vec<_> = (1..=5)
                        .filter(|index| selected(index) && !rows.contains(index))
                        .collect();
                    rows.extend(missing);
                }
                let options = rows
                    .into_iter()
                    .map(|index| SelectOption::new(format!("s{index}"), label(index)));
                Ok::<_, ResourceError>(RemoteOptionsPage::new(options, found.len() > start + 2))
            }
        })
}

#[derive(Clone, Default)]
struct Reports {
    multiple: bool,
    drafting: bool,
    queries: Queries,
    lists: Arc<AtomicUsize>,
}

impl ResourceContract for Reports {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Report".to_owned()
    }

    fn table_for(&self, state: &TableState) -> Table {
        let site = site_filter(&self.queries);
        let site = if self.multiple { site.multiple() } else { site };
        let market = SelectFilter::make("market").options([FilterOption::new("eu", "欧洲")]);
        let bar = FilterBar::new().basic(site).basic(market);
        Table::make(state)
            .column(TextColumn::make("title").label("Title"))
            .filter_bar(if self.drafting { bar.query() } else { bar })
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        Ok(MemoryRecords::new(vec![json!({"id": 1, "title": "Row"})])
            .load(&TableQuery::new())
            .await?)
    }
}

fn runtime(reports: &Reports) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let reports = reports.clone();
    runtime
        .page("/reports", move || {
            ListPage::with_routes(reports.clone(), ResourceRoutes::new("/reports"))
        })
        .expect("page registers");
    runtime
}

/// 下拉里的选项值；宽窄屏各渲染一份同名控件时只算一遍。
fn options(html: &str, field: &str) -> Vec<String> {
    let mut values: Vec<String> = Vec::new();
    for rest in html
        .split(&format!("data-livecell-key=\"option:{field}:"))
        .skip(1)
    {
        let value = rest.split('"').next().unwrap().to_owned();
        if !values.contains(&value) {
            values.push(value);
        }
    }
    values
}

/// 筛选标签上的文字。
fn chips(html: &str) -> Vec<String> {
    crate::fly::strip_kx_anchors(html)
        .split("class=\"kxed-filter-chip-value\">")
        .skip(1)
        .map(|rest| rest.split('<').next().unwrap().to_owned())
        .collect()
}

const SITE: &str = "$table.reports.f_site";

#[tokio::test]
async fn a_value_from_the_url_is_named_and_searching_only_replaces_the_options() {
    let reports = Reports::default();
    let runtime = runtime(&reports);
    let mut page = runtime
        .test(
            "/reports?reports_f_site=s5&reports_f_market=eu",
            Viewer::anonymous(),
        )
        .await
        .expect("mount");
    assert_eq!(options(page.html(), SITE), ["s1", "s2", "s5"]);
    assert_eq!(chips(page.html()), ["Site 5", "欧洲"]);
    page.assert_see("placeholder=\"Site 5\"")
        .assert_see(&format!("data-livecell-model=\"field:{SITE}:search\""));
    {
        let queries = reports.queries.lock().unwrap();
        assert_eq!(queries.len(), 1);
        assert_eq!(queries[0].selected, ["s5"]);
        assert_eq!(queries[0].get_str("market"), Some("eu"));
    }
    let lists = reports.lists.load(Ordering::SeqCst);

    page.set(format!("field:{SITE}:search"), "Site 3")
        .sync()
        .await
        .expect("search");
    assert_eq!(options(page.html(), SITE), ["s3"]);
    assert_eq!(chips(page.html()), ["Site 5", "欧洲"]);
    page.assert_see("placeholder=\"Site 5\"");

    page.set(format!("field:{SITE}:search"), "Site")
        .sync()
        .await
        .expect("search again");
    page.call("$field.loadMore", [json!(SITE), json!("Site")])
        .await
        .expect("load more");
    assert_eq!(options(page.html(), SITE), ["s1", "s2", "s3", "s4"]);
    assert_eq!(
        reports.lists.load(Ordering::SeqCst),
        lists,
        "搜索与翻页不重新取列表"
    );

    // 选中搜到的一项后重新取数，名称不丢；清空后回到全部。
    page.set(format!("field:{SITE}"), "s4")
        .sync()
        .await
        .expect("pick");
    assert_eq!(chips(page.html()), ["Site 4", "欧洲"]);
    assert!(reports.lists.load(Ordering::SeqCst) > lists);
    page.set(format!("field:{SITE}"), "")
        .sync()
        .await
        .expect("clear");
    assert_eq!(chips(page.html()), ["欧洲"]);
}

#[tokio::test]
async fn multiple_values_picked_across_searches_keep_their_names() {
    let reports = Reports {
        multiple: true,
        ..Reports::default()
    };
    let runtime = runtime(&reports);
    let mut page = runtime
        .test("/reports?reports_f_site=s5", Viewer::anonymous())
        .await
        .expect("mount");
    // 收起下拉才一次提交整组，中间换过两次词。
    for word in ["Site 3", "Site 4"] {
        page.set(format!("field:{SITE}:search"), word)
            .sync()
            .await
            .expect("search");
    }
    page.set(format!("field:{SITE}"), json!(["s3", "s4", "s5"]))
        .sync()
        .await
        .expect("commit");
    let chip = chips(page.html()).join(", ");
    for name in ["Site 3", "Site 4", "Site 5"] {
        assert!(chip.contains(name), "{name}: {chip}");
    }

    // 不在当前结果里的已选项也能移除。
    page.set(format!("field:{SITE}"), json!(["s4"]))
        .sync()
        .await
        .expect("remove");
    assert_eq!(chips(page.html()), ["Site 4"]);
}

#[tokio::test]
async fn drafted_filters_search_through_the_same_options() {
    let reports = Reports {
        drafting: true,
        ..Reports::default()
    };
    let runtime = runtime(&reports);
    let mut page = runtime
        .test("/reports", Viewer::anonymous())
        .await
        .expect("mount");
    let draft = "$table.reports.draft_site";
    page.set(format!("field:{draft}:search"), "Site 4")
        .sync()
        .await
        .expect("search");
    assert_eq!(options(page.html(), draft), ["s4"]);
    page.set(format!("field:{draft}"), "s4")
        .set(format!("field:{draft}:search"), "Site 1")
        .sync()
        .await
        .expect("pick, then search again");
    assert_eq!(options(page.html(), draft), ["s1"]);
    page.assert_see("placeholder=\"Site 4\"");
    let last = reports.queries.lock().unwrap().last().unwrap().clone();
    assert_eq!(last.selected, ["s4"]);
}

#[tokio::test]
async fn a_failing_first_page_leaves_the_list_open_with_the_raw_value() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/board", || {
            Board(FlyTable::new(
                "reports",
                Arc::new(MemoryRecords::new([json!({"id": "1", "title": "Row"})])),
                |state| {
                    let site = SelectFilter::make("site").remote_options(|_| async {
                        Err::<RemoteOptionsPage, _>(ResourceError::failed("down"))
                    });
                    Table::make(state)
                        .column(TextColumn::make("title"))
                        .filter_bar(FilterBar::new().basic(site))
                },
            ))
        })
        .unwrap();
    let page = runtime
        .test("/board?reports_f_site=s5", Viewer::anonymous())
        .await
        .unwrap();
    assert!(options(page.html(), SITE).is_empty());
    page.assert_see("placeholder=\"s5\"");
}

struct Board(FlyTable);

impl LiveComponent for Board {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.0.mount(ctx).await.map_err(crate::LiveError::from)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let _ = self.0.handle_event(&event, ctx).await;
        Ok(())
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        self.0.render(ctx)
    }

    fn schema_state(&self) -> Value {
        self.0.schema_state()
    }
}

#[tokio::test]
async fn standalone_tables_search_remote_filters_too() {
    let queries = Queries::default();
    let runtime = LivecellRuntime::default();
    let shared = queries.clone();
    runtime
        .page("/board", move || {
            let queries = shared.clone();
            Board(FlyTable::new(
                "reports",
                Arc::new(MemoryRecords::new([json!({"id": "1", "title": "Row"})])),
                move |state| {
                    Table::make(state)
                        .column(TextColumn::make("title"))
                        .filter_bar(FilterBar::new().basic(site_filter(&queries)))
                },
            ))
        })
        .unwrap();
    let mut page = runtime
        .test("/board?reports_f_site=s5", Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(options(page.html(), SITE), ["s1", "s2", "s5"]);
    page.set(format!("field:{SITE}:search"), "Site 3")
        .sync()
        .await
        .unwrap();
    assert_eq!(options(page.html(), SITE), ["s3"]);
    page.assert_see("placeholder=\"Site 5\"");
}
