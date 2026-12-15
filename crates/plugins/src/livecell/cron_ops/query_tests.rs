use super::{CronAdmin, CronSchedulePageView, CronScheduleView, CronSchedulesResource};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, PrincipalUid,
};
use kxed_livecell::fly::panel::{Panel, PanelAccess, PanelDefaults};
use kxed_livecell::fly::sdui::{
    LivecellRuntime, Locale, RecordPage, TableQuery, TableSort, Viewer,
};
use kxed_livecell::fly::{ResourceContract, ResourceError, ResourceErrorKind};
use kxed_livecell::ComponentFuture;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct AllowAllPanel;

impl PanelAccess for AllowAllPanel {
    async fn allows(&self, _panel: &str, _viewer: &Viewer, _path: &str) -> Result<bool, String> {
        Ok(true)
    }
}

struct AliceAuthorizer;

impl Authorizer for AliceAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            if request.principal.id() == "alice" {
                Ok(AuthzDecision::allow(vec!["alice-cron".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

/// 按游标分片返回记录，模拟真实存储的多页读取并支持 `task` 过滤。
struct PagedCronAdmin {
    rows: Vec<CronScheduleView>,
    chunk_size: usize,
}

impl CronAdmin for PagedCronAdmin {
    fn schedules<'a>(
        &'a self,
        task: Option<&'a str>,
        after: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<CronSchedulePageView, ResourceError>> {
        Box::pin(async move {
            let filtered: Vec<CronScheduleView> = self
                .rows
                .iter()
                .filter(|row| task.is_none_or(|expected| row.task == expected))
                .cloned()
                .collect();
            let start = match after {
                None => 0,
                Some(cursor) => cursor
                    .parse::<usize>()
                    .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))?,
            };
            let step = limit.min(self.chunk_size).max(1);
            let end = start.saturating_add(step).min(filtered.len());
            let next = (end < filtered.len()).then(|| end.to_string());
            Ok(CronSchedulePageView {
                rows: filtered[start..end].to_vec(),
                next,
            })
        })
    }

    fn trigger<'a>(&'a self, _id: &'a str) -> ComponentFuture<'a, Result<String, ResourceError>> {
        Box::pin(async move { Ok("task-1".to_owned()) })
    }
}

fn ts(secs: u64) -> Option<SystemTime> {
    Some(UNIX_EPOCH + Duration::from_secs(secs))
}

fn schedule(
    id: &str,
    name: &str,
    task: &str,
    declared: bool,
    next_fire_at: Option<SystemTime>,
) -> CronScheduleView {
    CronScheduleView {
        id: id.to_owned(),
        name: name.to_owned(),
        label: None,
        description: None,
        task: task.to_owned(),
        expression: "0 * * * *".to_owned(),
        misfire: "default".to_owned(),
        overlap: "default".to_owned(),
        declared,
        next_fire_at,
    }
}

fn fixture_rows() -> Vec<CronScheduleView> {
    vec![
        schedule("id-1", "zeta-none", "jobs.sync", false, None),
        schedule("id-2", "beta", "jobs.report", true, ts(3_000)),
        schedule("id-3", "alpha", "jobs.cleanup", true, None),
        schedule("id-4", "delta-sync", "jobs.sync", true, ts(1_000)),
        schedule("id-5", "gamma", "jobs.cleanup", false, ts(2_000)),
        schedule("id-6", "epsilon-sync", "jobs.sync", false, ts(1_000)),
    ]
}

fn operator() -> Viewer {
    let authorizer: Arc<dyn Authorizer> = Arc::new(AliceAuthorizer);
    Viewer::authenticated("alice")
        .with_tenant("ops")
        .with_principal(PrincipalUid::new("user", "alice").unwrap())
        .with_authorizer(authorizer)
}

fn resource_with(rows: Vec<CronScheduleView>, chunk_size: usize) -> CronSchedulesResource {
    let admin: Arc<dyn CronAdmin> = Arc::new(PagedCronAdmin { rows, chunk_size });
    CronSchedulesResource::new(admin)
}

fn setup_runtime(rows: Vec<CronScheduleView>, defaults: PanelDefaults) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let catalog = kxed_livecell::fly::i18n::catalog_builder().unwrap().build();
    let supported = catalog.locales();
    Panel::new("admin", "/admin", Arc::new(AllowAllPanel))
        .defaults(defaults)
        .resource(resource_with(rows, 2))
        .register(&runtime)
        .unwrap();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    runtime
}

fn row_names(page: &RecordPage) -> Vec<String> {
    page.records()
        .iter()
        .map(|record| record.value()["name"].as_str().unwrap().to_owned())
        .collect()
}

async fn sorted_names(
    resource: &CronSchedulesResource,
    viewer: &Viewer,
    sorts: &[TableSort],
) -> Vec<String> {
    let query = TableQuery::new().with_sorts(sorts.iter().cloned());
    row_names(&resource.list(viewer, &query).await.unwrap())
}

fn th_for_label<'a>(html: &'a str, label: &str) -> &'a str {
    html.split("<th")
        .skip(1)
        .filter_map(|chunk| chunk.split("</th").next())
        .find(|cell| cell.contains(label))
        .unwrap_or_else(|| panic!("missing <th> for `{label}` in:\n{html}"))
}

#[tokio::test]
async fn table_defaults_and_headers_declare_sortable_columns_and_default_aria_sort() {
    let defaults = CronSchedulesResource::table_defaults();
    assert!(!defaults.uses_cursor());
    assert_eq!(defaults.sorts(), &[TableSort::ascending("next_fire_at")]);

    let runtime = setup_runtime(fixture_rows(), PanelDefaults::new());
    let page = runtime
        .mount_localized(
            "/admin/cron-schedules",
            None,
            operator(),
            None,
            Locale::en(),
        )
        .await
        .unwrap();
    let html = page.html.as_str();

    assert!(th_for_label(html, "Next fire").contains("aria-sort=\"ascending\""));
    assert!(th_for_label(html, "Name").contains("aria-sort=\"none\""));
    assert!(th_for_label(html, "Task").contains("aria-sort=\"none\""));
    assert!(th_for_label(html, "Status").contains("aria-sort=\"none\""));
    assert!(!th_for_label(html, "Expression").contains("aria-sort="));
    assert!(!th_for_label(html, "Misfire").contains("aria-sort="));
    assert!(!th_for_label(html, "Overlap").contains("aria-sort="));

    // 默认按 next_fire_at ASC 且 None 排末尾，同时间按 name ASC 打破平局。
    let expected = [
        "delta-sync",
        "epsilon-sync",
        "gamma",
        "beta",
        "alpha",
        "zeta-none",
    ];
    let positions: Vec<usize> = expected
        .iter()
        .map(|name| {
            html.find(name)
                .unwrap_or_else(|| panic!("missing `{name}`"))
        })
        .collect();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "{html}");
}

#[tokio::test]
async fn single_column_sorts_cover_name_task_declared_and_next_fire_at_none_last() {
    let resource = resource_with(fixture_rows(), 2);
    let viewer = operator();
    let cases: &[(&str, TableSort, [&str; 6])] = &[
        (
            "name asc",
            TableSort::ascending("name"),
            [
                "alpha",
                "beta",
                "delta-sync",
                "epsilon-sync",
                "gamma",
                "zeta-none",
            ],
        ),
        (
            "name desc",
            TableSort::descending("name"),
            [
                "zeta-none",
                "gamma",
                "epsilon-sync",
                "delta-sync",
                "beta",
                "alpha",
            ],
        ),
        (
            "task asc",
            TableSort::ascending("task"),
            [
                "alpha",
                "gamma",
                "beta",
                "delta-sync",
                "epsilon-sync",
                "zeta-none",
            ],
        ),
        (
            "task desc",
            TableSort::descending("task"),
            [
                "zeta-none",
                "epsilon-sync",
                "delta-sync",
                "beta",
                "gamma",
                "alpha",
            ],
        ),
        (
            "declared asc",
            TableSort::ascending("declared"),
            [
                "epsilon-sync",
                "gamma",
                "zeta-none",
                "alpha",
                "beta",
                "delta-sync",
            ],
        ),
        (
            "declared desc",
            TableSort::descending("declared"),
            [
                "delta-sync",
                "beta",
                "alpha",
                "zeta-none",
                "gamma",
                "epsilon-sync",
            ],
        ),
        (
            "next_fire_at asc",
            TableSort::ascending("next_fire_at"),
            [
                "delta-sync",
                "epsilon-sync",
                "gamma",
                "beta",
                "alpha",
                "zeta-none",
            ],
        ),
        (
            "next_fire_at desc",
            TableSort::descending("next_fire_at"),
            [
                "beta",
                "gamma",
                "epsilon-sync",
                "delta-sync",
                "zeta-none",
                "alpha",
            ],
        ),
    ];
    for (label, sort, expected) in cases {
        let actual = sorted_names(&resource, &viewer, std::slice::from_ref(sort)).await;
        assert_eq!(actual, expected.as_slice(), "case `{label}` failed");
    }
}

#[tokio::test]
async fn multi_column_sort_respects_priority_and_same_direction_tie_breaker() {
    let resource = resource_with(fixture_rows(), 2);
    let viewer = operator();

    let by_declared_then_next = sorted_names(
        &resource,
        &viewer,
        &[
            TableSort::descending("declared"),
            TableSort::ascending("next_fire_at"),
        ],
    )
    .await;
    assert_eq!(
        by_declared_then_next,
        [
            "delta-sync",
            "beta",
            "alpha",
            "epsilon-sync",
            "gamma",
            "zeta-none"
        ]
    );

    // 末列为 task DESC，相同 declared + task 时 tie-breaker 按 name DESC 排。
    let by_declared_then_task = sorted_names(
        &resource,
        &viewer,
        &[
            TableSort::ascending("declared"),
            TableSort::descending("task"),
        ],
    )
    .await;
    assert_eq!(
        by_declared_then_task,
        [
            "zeta-none",
            "epsilon-sync",
            "gamma",
            "delta-sync",
            "beta",
            "alpha"
        ]
    );
}

#[tokio::test]
async fn cross_page_pagination_matches_page_and_cursor_modes_consistently() {
    let resource = resource_with(fixture_rows(), 2);
    let viewer = operator();
    let expected = [
        "delta-sync",
        "epsilon-sync",
        "gamma",
        "beta",
        "alpha",
        "zeta-none",
    ];

    let mut paged = Vec::new();
    for page_no in 1..=3 {
        let query = TableQuery::new()
            .with_sort(TableSort::ascending("next_fire_at"))
            .with_per_page(2)
            .with_page(page_no);
        let page = resource.list(&viewer, &query).await.unwrap();
        assert!(page.cursors().is_none());
        assert_eq!(page.total(), Some(6));
        assert_eq!(page.has_more(), page_no < 3);
        paged.extend(row_names(&page));
    }
    assert_eq!(paged, expected);

    let mut cursored = Vec::new();
    let mut next_token: Option<String> = None;
    let last_prev = loop {
        let mut query = TableQuery::new()
            .cursor_pagination()
            .with_sort(TableSort::ascending("next_fire_at"))
            .with_per_page(2);
        query.set_cursor(next_token.clone());
        let page = resource.list(&viewer, &query).await.unwrap();
        let cursors = page.cursors().expect("cursor mode must return cursors");
        let prev = cursors.previous().map(str::to_owned);
        cursored.extend(row_names(&page));
        match cursors.next() {
            Some(token) => next_token = Some(token.to_owned()),
            None => break prev,
        }
    };
    assert_eq!(cursored, expected);

    let mut back_query = TableQuery::new()
        .cursor_pagination()
        .with_sort(TableSort::ascending("next_fire_at"))
        .with_per_page(2);
    back_query.set_cursor(last_prev);
    let prev_page = resource.list(&viewer, &back_query).await.unwrap();
    assert_eq!(row_names(&prev_page), ["gamma", "beta"]);

    let mut bad_cursor = TableQuery::new().cursor_pagination();
    bad_cursor.set_cursor(Some("invalid-token".to_owned()));
    assert_eq!(
        resource
            .list(&viewer, &bad_cursor)
            .await
            .unwrap_err()
            .kind(),
        ResourceErrorKind::Invalid
    );

    let filtered_query = TableQuery::new()
        .with_filter("task", json!("jobs.sync"))
        .with_search("-sync")
        .with_sort(TableSort::descending("name"));
    let filtered = resource.list(&viewer, &filtered_query).await.unwrap();
    assert_eq!(filtered.total(), Some(2));
    assert_eq!(row_names(&filtered), ["epsilon-sync", "delta-sync"]);

    // 即使 PanelDefaults 切到游标分页，列表挂载也不应触发分页模式不匹配报错。
    let cursor_runtime = setup_runtime(fixture_rows(), PanelDefaults::new().cursor_pagination());
    let mounted = cursor_runtime
        .mount_localized(
            "/admin/cron-schedules",
            None,
            operator(),
            None,
            Locale::en(),
        )
        .await
        .unwrap();
    assert!(mounted.html.contains("delta-sync"), "{}", mounted.html);
    assert!(!mounted.html.contains("contact your administrator"));
}

#[tokio::test]
async fn url_sort_query_updates_rendered_aria_sort_and_row_order() {
    let runtime = setup_runtime(fixture_rows(), PanelDefaults::new());
    let page = runtime
        .mount_localized(
            "/admin/cron-schedules",
            Some("admin-cron-schedules_sort=name&admin-cron-schedules_dir=desc"),
            operator(),
            None,
            Locale::en(),
        )
        .await
        .unwrap();
    let html = page.html.as_str();
    assert!(th_for_label(html, "Name").contains("aria-sort=\"descending\""));
    assert!(th_for_label(html, "Next fire").contains("aria-sort=\"none\""));
    assert!(html.find("zeta-none").unwrap() < html.find("alpha").unwrap());
}
