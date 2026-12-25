use super::{dead_letters, queues, requests};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, FilterPlan, FilterRequest,
};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, GuardName, Identity, PageMeta, RequestContext};
use kxed_livecell::fly::ResourceError;
use kxed_livecell::fly::ops::{
    DeadLetter, DeadLetterPage, InspectedRequest, QueueAdmin, QueueStatus, RequestLog,
};
use kxed_livecell::fly::sdui::ComponentFuture;
use kxed_runtime::procedure::{AppCtxProcedures, ListInput, SortDirection, SortKey};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct AllowAll;

impl Authorizer for AllowAll {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async { Ok(AuthzDecision::allow(vec!["allow_all".into()], 1)) })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

fn ops_ctx(state: AppState) -> AppCtx {
    let authz: Arc<dyn Authorizer> = Arc::new(AllowAll);
    state.insert("test::authz", authz).unwrap();
    let request = RequestContext::new("request", state);
    let identity = Identity::new(GuardName::new("user").unwrap(), "ops-1", "session").unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    AppCtx::with_request(request)
}

fn sort_key(column: &str, direction: SortDirection) -> SortKey {
    SortKey {
        column: column.to_owned(),
        direction,
    }
}

fn ts(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

struct StubQueueAdmin {
    queues: Vec<QueueStatus>,
    dead: Vec<DeadLetter>,
}

impl QueueAdmin for StubQueueAdmin {
    fn queues(&self) -> ComponentFuture<'_, Result<Vec<QueueStatus>, ResourceError>> {
        let rows = self.queues.clone();
        Box::pin(async move { Ok(rows) })
    }

    fn pause<'a>(&'a self, _queue: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async { Ok(()) })
    }

    fn resume<'a>(&'a self, _queue: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async { Ok(()) })
    }

    fn dead_letters<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<DeadLetterPage, ResourceError>> {
        // 模拟 SqlTaskStore 原生按 (failed_at ASC, id ASC) 游标返回。
        let mut sorted = self.dead.clone();
        sorted.sort_by(|a, b| a.failed_at.cmp(&b.failed_at).then_with(|| a.id.cmp(&b.id)));
        let start = after
            .and_then(|c| c.strip_prefix("native:"))
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0);
        let end = (start + limit).min(sorted.len());
        let next = (end < sorted.len()).then(|| format!("native:{end}"));
        let letters = if start < sorted.len() {
            sorted[start..end].to_vec()
        } else {
            Vec::new()
        };
        Box::pin(async move { Ok(DeadLetterPage { letters, next }) })
    }

    fn replay<'a>(&'a self, id: &'a str) -> ComponentFuture<'a, Result<String, ResourceError>> {
        let id = id.to_owned();
        Box::pin(async move { Ok(id) })
    }

    fn purge<'a>(&'a self, ids: &'a [String]) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        let n = ids.len() as u64;
        Box::pin(async move { Ok(n) })
    }
}

struct StubRequestLog(Vec<InspectedRequest>);

impl RequestLog for StubRequestLog {
    fn requests(
        &self,
        before: Option<u64>,
        limit: usize,
    ) -> ComponentFuture<'_, Result<Vec<InspectedRequest>, ResourceError>> {
        let mut rows: Vec<_> = self
            .0
            .iter()
            .filter(|row| before.is_none_or(|b| row.id < b))
            .cloned()
            .collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.id));
        rows.truncate(limit);
        Box::pin(async move { Ok(rows) })
    }

    fn request(
        &self,
        id: u64,
    ) -> ComponentFuture<'_, Result<Option<InspectedRequest>, ResourceError>> {
        let found = self.0.iter().find(|row| row.id == id).cloned();
        Box::pin(async move { Ok(found) })
    }
}

#[tokio::test]
async fn ops_queues_list_sorts_by_requested_column_with_name_tie_breaker() {
    let admin: Arc<dyn QueueAdmin> = Arc::new(StubQueueAdmin {
        queues: vec![
            QueueStatus {
                name: "mail".to_owned(),
                paused: true,
                paused_until: None,
                scheduled: 1,
                queued: 5,
                running: 0,
                waiting: 0,
            },
            QueueStatus {
                name: "default".to_owned(),
                paused: false,
                paused_until: None,
                scheduled: 2,
                queued: 2,
                running: 1,
                waiting: 1,
            },
            QueueStatus {
                name: "billing".to_owned(),
                paused: false,
                paused_until: None,
                scheduled: 0,
                queued: 10,
                running: 2,
                waiting: 0,
            },
        ],
        dead: Vec::new(),
    });
    let state = AppState::default();
    state.insert("test::queue_admin", admin).unwrap();
    let ctx = ops_ctx(state);

    let default = ctx.call(queues::list, ListInput::default()).await.unwrap();
    let names: Vec<_> = default.data.iter().map(|q| q.name.as_str()).collect();
    assert_eq!(names, ["billing", "default", "mail"]);

    let by_unfinished = ctx
        .call(
            queues::list,
            ListInput {
                sort: vec![sort_key("unfinished", SortDirection::Descending)],
                ..ListInput::default()
            },
        )
        .await
        .unwrap();
    let names: Vec<_> = by_unfinished.data.iter().map(|q| q.name.as_str()).collect();
    // unfinished: billing=12, default=6, mail=6；同值按主方向(DESC) name 倒序 -> mail 在 default 前。
    assert_eq!(names, ["billing", "mail", "default"]);

    let by_paused = ctx
        .call(
            queues::list,
            ListInput {
                sort: vec![sort_key("paused", SortDirection::Descending)],
                ..ListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(by_paused.data[0].name, "mail");

    let bad = ctx
        .call(
            queues::list,
            ListInput {
                sort: vec![sort_key("unknown", SortDirection::Ascending)],
                ..ListInput::default()
            },
        )
        .await;
    assert!(bad.is_err());
}

#[tokio::test]
async fn ops_dead_letters_list_defaults_to_failed_at_desc_and_supports_asc_and_name_sort() {
    let admin: Arc<dyn QueueAdmin> = Arc::new(StubQueueAdmin {
        queues: Vec::new(),
        dead: vec![
            DeadLetter {
                id: "d1".to_owned(),
                name: "zeta".to_owned(),
                failed_at: ts(100),
                failure_code: None,
                failure: None,
            },
            DeadLetter {
                id: "d2".to_owned(),
                name: "alpha".to_owned(),
                failed_at: ts(300),
                failure_code: None,
                failure: None,
            },
            DeadLetter {
                id: "d3".to_owned(),
                name: "beta".to_owned(),
                failed_at: ts(200),
                failure_code: None,
                failure: None,
            },
        ],
    });
    let state = AppState::default();
    state.insert("test::queue_admin", admin).unwrap();
    let ctx = ops_ctx(state);

    // 默认按 failed_at DESC 分页：第一页 [d2(300), d3(200)]，第二页 [d1(100)]。
    let p1 = ctx
        .call(
            dead_letters::list,
            ListInput {
                per_page: Some(2),
                ..ListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        p1.data.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
        ["d2", "d3"]
    );
    let PageMeta::Cursor {
        next_cursor: Some(c1),
        has_more: true,
        ..
    } = p1.meta
    else {
        panic!("expected cursor page with has_more");
    };
    let p2 = ctx
        .call(
            dead_letters::list,
            ListInput {
                per_page: Some(2),
                after: Some(c1),
                ..ListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        p2.data.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
        ["d1"]
    );

    // failed_at ASC 走原生游标通道。
    let asc = ctx
        .call(
            dead_letters::list,
            ListInput {
                per_page: Some(2),
                sort: vec![sort_key("failed_at", SortDirection::Ascending)],
                ..ListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        asc.data.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
        ["d1", "d3"]
    );

    // 按 name ASC 排序。
    let by_name = ctx
        .call(
            dead_letters::list,
            ListInput {
                sort: vec![sort_key("name", SortDirection::Ascending)],
                ..ListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        by_name
            .data
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "beta", "zeta"]
    );

    assert!(
        ctx.call(
            dead_letters::list,
            ListInput {
                sort: vec![sort_key("failure", SortDirection::Ascending)],
                ..ListInput::default()
            },
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn ops_requests_list_sorts_by_time_latency_and_statements_with_id_tie_breaker() {
    let make = |id: u64, secs: u64, elapsed_ms: u64, stmts: u64, stmt_ms: u64| InspectedRequest {
        id,
        request_id: format!("req-{id}"),
        method: "GET".to_owned(),
        route: "/orders".to_owned(),
        status: 200,
        started_at: ts(secs),
        elapsed: Duration::from_millis(elapsed_ms),
        statement_count: stmts,
        statement_elapsed: Duration::from_millis(stmt_ms),
        statements: Vec::new(),
        logs: Vec::new(),
        logs_omitted: 0,
    };
    let log: Arc<dyn RequestLog> = Arc::new(StubRequestLog(vec![
        make(1, 100, 50, 2, 10),
        make(2, 200, 120, 5, 80),
        make(3, 300, 120, 1, 5),
    ]));
    let state = AppState::default();
    state.insert("test::request_log", log).unwrap();
    let ctx = ops_ctx(state);

    let default = ctx
        .call(requests::list, ListInput::default())
        .await
        .unwrap();
    assert_eq!(
        default
            .data
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        ["3", "2", "1"]
    );

    let by_elapsed = ctx
        .call(
            requests::list,
            ListInput {
                sort: vec![sort_key("elapsed_ms", SortDirection::Descending)],
                ..ListInput::default()
            },
        )
        .await
        .unwrap();
    // 2 与 3 同为 120ms，按主方向(DESC) id tie-breaker -> 3 在 2 前。
    assert_eq!(
        by_elapsed
            .data
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        ["3", "2", "1"]
    );

    let by_stmts = ctx
        .call(
            requests::list,
            ListInput {
                per_page: Some(2),
                sort: vec![sort_key("statement_count", SortDirection::Descending)],
                ..ListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        by_stmts
            .data
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        ["2", "1"]
    );
    let PageMeta::Cursor {
        next_cursor: Some(c1),
        has_more: true,
        ..
    } = by_stmts.meta
    else {
        panic!("expected cursor page");
    };
    let p2 = ctx
        .call(
            requests::list,
            ListInput {
                per_page: Some(2),
                after: Some(c1),
                sort: vec![sort_key("statement_count", SortDirection::Descending)],
                ..ListInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        p2.data.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["3"]
    );

    assert!(
        ctx.call(
            requests::list,
            ListInput {
                sort: vec![sort_key("route", SortDirection::Ascending)],
                ..ListInput::default()
            },
        )
        .await
        .is_err()
    );
}

#[test]
fn builtin_procedures_declare_no_unbounded_wide_integers() {
    use kxed_runtime::procedure::document::wide_integers;
    let builtins = [
        "session.current",
        "upload.begin",
        "task.status",
        "task.cancel",
    ];
    let mut seen = Vec::new();
    let mut wide = Vec::new();
    for registration in kxed_runtime::procedure::procedures() {
        let descriptor = registration.descriptor;
        if descriptor.name.starts_with("ops.") || builtins.contains(&descriptor.name) {
            seen.push(descriptor.name);
            wide.extend(
                wide_integers(descriptor)
                    .into_iter()
                    .map(|path| format!("{}:{path}", descriptor.name)),
            );
        }
    }
    for name in ["ops.queues.list", "ops.requests.find", "session.current"] {
        assert!(
            seen.contains(&name),
            "builtin {name} is not registered: {seen:?}"
        );
    }
    assert!(
        wide.is_empty(),
        "builtin procedures with wide int64 fields: {wide:?}"
    );
}
