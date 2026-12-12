//! 顶栏全局搜索：只列 viewer 能进的 Resource 与能查看的记录，被拒的 Resource 连分组都不出现，一组失败只在该组报错。

mod undecided;

use super::{counters, Access, Counter};
use crate::fly::panel::{Panel, PanelAccess};
use crate::fly::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::{
    cell_text, LiveTest, LivecellRuntime, PageLanguage, Schema, SearchQuery, Viewer,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

const TERM: &str = "field:$search.fly-global.term";

#[derive(Default)]
struct ShelfData {
    rows: Vec<Value>,
    listed: bool,
    /// 列表权限再放行这么多次之后开始返回可重试的故障。
    lists_before_outage: Option<usize>,
    hidden: BTreeSet<u64>,
    failing: bool,
    skipped: bool,
    searches: usize,
}

/// `N` 区分地址与名字，同一种实现因此能在一个 Panel 里注册多份。
#[derive(Clone, Default)]
struct Shelf<const N: u8>(Arc<Mutex<ShelfData>>);

impl<const N: u8> Shelf<N> {
    fn of(titles: &[&str]) -> Self {
        let rows = titles
            .iter()
            .zip(1..)
            .map(|(title, id): (&&str, u64)| json!({"id": id, "title": title}))
            .collect();
        Self(Arc::new(Mutex::new(ShelfData {
            rows,
            listed: true,
            ..ShelfData::default()
        })))
    }

    fn data(&self) -> std::sync::MutexGuard<'_, ShelfData> {
        self.0.lock().expect("shelf data")
    }
}

impl<const N: u8> ResourceContract for Shelf<N> {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new(format!("/shelf-{N}"))
    }

    fn label() -> String {
        format!("Shelf {N}")
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn record_id(record: &Value) -> u64 {
        record.get("id").and_then(Value::as_u64).unwrap_or_default()
    }

    fn record_label(record: &Value, _: &impl PageLanguage) -> String {
        cell_text(record.get("title"))
    }

    async fn access(&self, _: &Viewer, id: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        let mut data = self.data();
        if let (Some(left), None) = (data.lists_before_outage.as_mut(), id) {
            if *left == 0 {
                return Err(ResourceError::failed(format!(
                    "Shelf {N} permissions are down"
                )));
            }
            *left -= 1;
        }
        Ok(match id {
            None if data.listed => ResourceAccess::all(),
            None => ResourceAccess::none(),
            Some(id) if data.hidden.contains(id) => ResourceAccess::none(),
            Some(_) => ResourceAccess::all(),
        })
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found(
            "Shelf records open in their own test",
        ))
    }

    fn has_global_search() -> bool {
        true
    }

    async fn global_search(
        &self,
        _: &Viewer,
        query: &SearchQuery,
    ) -> Result<Option<Vec<Value>>, ResourceError> {
        let mut data = self.data();
        data.searches += 1;
        if data.skipped {
            return Ok(None);
        }
        if data.failing {
            return Err(ResourceError::failed("Shelf index is down"));
        }
        let term = query.term().to_lowercase();
        let hits = data
            .rows
            .iter()
            .filter(|row| cell_text(row.get("title")).to_lowercase().contains(&term));
        Ok(Some(hits.cloned().collect()))
    }
}

/// 按路径细分权限的应用：`denied` 里的地址导航不出现、打开 403。
struct Paths {
    denied: &'static str,
}

impl PanelAccess for Paths {
    async fn allows(&self, _: &str, _: &Viewer, path: &str) -> Result<bool, String> {
        Ok(path != self.denied)
    }
}

fn panel(first: &Shelf<1>, second: &Shelf<2>, third: &Shelf<3>) -> LivecellRuntime {
    panel_with(
        Arc::new(Access(AtomicBool::new(true))),
        first,
        second,
        third,
    )
}

fn panel_with(
    access: Arc<impl PanelAccess>,
    first: &Shelf<1>,
    second: &Shelf<2>,
    third: &Shelf<3>,
) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/t/{tenant}", access)
        .tenant_parameter("tenant")
        .with_global_search()
        .page("work", "Workbench", || Counter {
            calls: Arc::default(),
            drops: Arc::default(),
        })
        .resource(first.clone())
        .resource(second.clone())
        .resource(third.clone())
        .register(&runtime)
        .unwrap();
    runtime
}

fn viewer() -> Viewer {
    Viewer::authenticated("alice").with_tenant("alpha")
}

async fn search(page: &mut LiveTest<'_>, term: &str) -> String {
    let result = page.set(TERM, term).sync().await.unwrap();
    let raw = serde_json::to_string(&result.effects)
        .unwrap()
        .replace("\\\"", "\"");
    crate::fly::strip_kx_anchors(&raw)
}

fn group(label: &str) -> String {
    format!("kxed-global-search-group-label\">{label}<")
}

#[tokio::test]
async fn global_search_lists_only_the_records_the_viewer_may_view() {
    let first = Shelf::<1>::of(&["Alpha one", "Alpha two", "Beta"]);
    first.data().hidden.insert(2);
    let second = Shelf::<2>::of(&["Alpha secret"]);
    second.data().listed = false;
    let third = Shelf::<3>::of(&["Alpha skipped"]);
    third.data().skipped = true;
    let runtime = panel(&first, &second, &third);
    let mut page = runtime.test("/t/alpha/work", viewer()).await.unwrap();
    page.assert_see("data-livecell-model=\"field:$search.fly-global.term\"");

    let html = search(&mut page, "alpha").await;
    assert!(html.contains(&group("Shelf 1")), "{html}");
    assert!(html.contains("Alpha one") && html.contains("href=\"/t/alpha/shelf-1/1\""));
    assert!(!html.contains("Alpha two") && !html.contains("Beta"));
    // 不能进列表的 Resource 与不参与的 Resource 都没有分组，条数也无从推断。
    assert!(!html.contains("Alpha secret") && !html.contains(&group("Shelf 2")));
    assert!(!html.contains("Alpha skipped") && !html.contains(&group("Shelf 3")));
    assert_eq!(html.matches("role=\"option\"").count(), 1);
}

#[tokio::test]
async fn global_search_reports_a_failed_group_and_keeps_the_others() {
    let first = Shelf::<1>::of(&["Alpha one"]);
    first.data().failing = true;
    let second = Shelf::<2>::of(&["Alpha two"]);
    let third = Shelf::<3>::default();
    let runtime = panel(&first, &second, &third);
    let mut page = runtime.test("/t/alpha/work", viewer()).await.unwrap();

    let html = search(&mut page, "alpha").await;
    let failed = html
        .find(&group("Shelf 1"))
        .expect("the failed group keeps its label");
    let notice = html.find("Could not search here").expect("the group error");
    assert!(failed < notice, "{html}");
    assert!(
        !html.contains("Shelf index is down"),
        "service errors stay out of the page"
    );
    assert!(html.contains(&group("Shelf 2")) && html.contains("href=\"/t/alpha/shelf-2/1\""));
    assert_eq!(html.matches("role=\"option\"").count(), 1);
}

/// 列表权限先于查询：被拒的 viewer 不触发 `global_search`，耗时上也就看不出那个 Resource 有没有匹配。
#[tokio::test]
async fn global_search_never_queries_a_resource_the_viewer_cannot_list() {
    let first = Shelf::<1>::of(&["Alpha one"]);
    let second = Shelf::<2>::of(&["Alpha secret"]);
    second.data().listed = false;
    let third = Shelf::<3>::of(&["Alpha three"]);
    let runtime = panel(&first, &second, &third);
    let mut page = runtime.test("/t/alpha/work", viewer()).await.unwrap();

    let html = search(&mut page, "alpha").await;
    assert!(
        html.contains("Alpha one") && html.contains("Alpha three"),
        "{html}"
    );
    assert!(!html.contains("Alpha secret") && !html.contains(&group("Shelf 2")));
    assert_eq!(first.data().searches, 1);
    assert_eq!(
        second.data().searches,
        0,
        "a denied Resource is never queried"
    );
    assert_eq!(third.data().searches, 1);
}

/// Panel 准入先于 Resource 自己的列表权限：`PanelAccess` 拒绝的列表地址，即使 Resource 放行 `List`，也不出现在搜索里、不被查询。
#[tokio::test]
async fn global_search_leaves_out_a_resource_whose_list_the_panel_access_denies() {
    let first = Shelf::<1>::of(&["Alpha one"]);
    let second = Shelf::<2>::of(&["Alpha secret"]);
    let third = Shelf::<3>::of(&["Alpha three"]);
    let access = Arc::new(Paths {
        denied: "/t/alpha/shelf-2",
    });
    let runtime = panel_with(access, &first, &second, &third);
    let mut page = runtime.test("/t/alpha/work", viewer()).await.unwrap();
    let opened = runtime.mount("/t/alpha/shelf-2", None, viewer()).await;
    assert!(opened.is_err(), "the denied list does not open");

    let html = search(&mut page, "alpha").await;
    assert!(
        html.contains(&group("Shelf 1")) && html.contains(&group("Shelf 3")),
        "{html}"
    );
    assert!(!html.contains("Alpha secret") && !html.contains(&group("Shelf 2")));
    assert_eq!(
        second.data().searches,
        0,
        "a Resource the panel denies is never queried"
    );
    assert_eq!((first.data().searches, third.data().searches), (1, 1));
}

/// 没有命中时说明能搜哪些记录，范围只含查过的 Resource：被拒与不参与的 Resource 名字不借它露出。
#[tokio::test]
async fn global_search_without_hits_names_only_the_resources_it_searched() {
    let first = Shelf::<1>::of(&["Alpha one"]);
    let second = Shelf::<2>::of(&["Alpha secret"]);
    second.data().listed = false;
    let third = Shelf::<3>::of(&["Alpha skipped"]);
    third.data().skipped = true;
    let runtime = panel(&first, &second, &third);
    let mut page = runtime.test("/t/alpha/work", viewer()).await.unwrap();

    let html = search(&mut page, "zzz").await;
    assert!(
        html.contains("No matching records. You can search: Shelf 1<"),
        "{html}"
    );
    assert_eq!(html.matches("role=\"option\"").count(), 0);
}

/// 占位文字写出能搜的范围：只含导航里已放行的 Resource，被 Panel 拒绝的名字不借它露出。
#[tokio::test]
async fn global_search_placeholder_names_the_admitted_searchable_resources() {
    let (first, second, third) = (
        Shelf::<1>::of(&[]),
        Shelf::<2>::of(&[]),
        Shelf::<3>::of(&[]),
    );
    let access = Arc::new(Paths {
        denied: "/t/alpha/shelf-2",
    });
    let runtime = panel_with(access, &first, &second, &third);
    let page = runtime.test("/t/alpha/work", viewer()).await.unwrap();
    page.assert_see("placeholder=\"Search Shelf 1, Shelf 3\"");
    page.assert_dont_see("Shelf 2");
}

#[tokio::test]
async fn global_search_is_absent_until_the_panel_turns_it_on() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let runtime = counters(access, Arc::default(), Arc::default());
    let page = runtime.test("/t/alpha/work", viewer()).await.unwrap();
    page.assert_dont_see("$search.fly-global");
}
