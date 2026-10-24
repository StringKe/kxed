use super::{mount, mount_zh, operator, operators, role_of, viewer};
use crate::ops::{
    InspectedLog, InspectedRequest, InspectedStatement, RequestLog, RequestsResource,
};
use crate::{ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation, ViewPage};
use kxed_livecell_sdui::{cell_text, ComponentFuture, LivecellRuntime, TableQuery, Viewer};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// 新的在后，与插件的环形缓冲同一顺序；`failing` 模拟读取面不可用。
#[derive(Clone, Default)]
struct FakeLog {
    requests: Arc<Mutex<Vec<InspectedRequest>>>,
    failing: bool,
}

impl FakeLog {
    fn read(&self) -> Result<Vec<InspectedRequest>, ResourceError> {
        match self.failing {
            true => Err(ResourceError::operation(ResourceErrorKind::Failed)),
            false => Ok(self.requests.lock().unwrap().clone()),
        }
    }
}

impl RequestLog for FakeLog {
    fn requests(
        &self,
        before: Option<u64>,
        limit: usize,
    ) -> ComponentFuture<'_, Result<Vec<InspectedRequest>, ResourceError>> {
        Box::pin(async move {
            let older =
                |request: &&InspectedRequest| before.is_none_or(|before| request.id < before);
            Ok(self
                .read()?
                .iter()
                .rev()
                .filter(older)
                .take(limit)
                .cloned()
                .collect())
        })
    }

    fn request(
        &self,
        id: u64,
    ) -> ComponentFuture<'_, Result<Option<InspectedRequest>, ResourceError>> {
        Box::pin(async move { Ok(self.read()?.into_iter().find(|request| request.id == id)) })
    }
}

fn request(id: u64, status: u16) -> InspectedRequest {
    InspectedRequest {
        id,
        request_id: format!("req-{id}"),
        method: "GET".to_owned(),
        route: "/orders/{id}".to_owned(),
        status,
        started_at: SystemTime::UNIX_EPOCH + Duration::from_secs(1_790_000_000 + id),
        elapsed: Duration::from_micros(2_500),
        statement_count: 3,
        statement_elapsed: Duration::from_micros(900),
        statements: vec![InspectedStatement {
            sql: "SELECT \"orders\".\"id\" FROM \"orders\" WHERE \"orders\".\"id\" = $1".to_owned(),
            count: 3,
            elapsed: Duration::from_micros(900),
            failures: 0,
        }],
        logs: vec![InspectedLog {
            level: "WARN".to_owned(),
            target: "shop::orders".to_owned(),
            message: "stock below threshold".to_owned(),
        }],
        logs_omitted: 0,
    }
}

fn page(log: &FakeLog) -> RequestsResource {
    RequestsResource::new(Arc::new(log.clone()), operators(), role_of).unwrap()
}

fn seeded(count: u64) -> FakeLog {
    let log = FakeLog::default();
    *log.requests.lock().unwrap() = (1..=count).map(|id| request(id, 200 + id as u16)).collect();
    log
}

async fn view(page: &RequestsResource, id: &str, viewer: Viewer) -> String {
    let runtime = LivecellRuntime::default();
    let resource = page.clone();
    let pattern = RequestsResource::routes().view_pattern().to_owned();
    runtime
        .page(pattern, move || ViewPage::make(resource.clone()))
        .expect("view route");
    let path = RequestsResource::routes().view(id);
    let mounted = runtime
        .mount(&path, None, viewer)
        .await
        .expect("mount view");
    mounted.html.__rendered().to_string()
}

#[tokio::test]
async fn operators_page_through_requests_newest_first_and_open_one_with_its_sql() {
    let log = seeded(5);
    let page = page(&log);
    let operator = operator();
    let list = page.access(&operator, None).await.unwrap();
    assert!(list.allows(ResourceOperation::List) && !list.allows(ResourceOperation::Create));
    let one = page.access(&operator, Some(&"5".to_owned())).await.unwrap();
    assert!(one.allows(ResourceOperation::View) && !one.allows(ResourceOperation::Delete));

    let mut query = TableQuery::new().cursor_pagination().with_per_page(2);
    let first = page.list(&operator, &query).await.unwrap();
    let ids: Vec<String> = first
        .records()
        .iter()
        .map(|row| cell_text(row.value().get("id")))
        .collect();
    assert_eq!(ids, ["5", "4"]);
    assert_eq!(first.records()[0].value()["status_class"], "2xx");
    let next = first
        .cursors()
        .and_then(|cursors| cursors.next())
        .expect("a second page");
    query.set_cursor(Some(next.to_owned()));
    let second = page.list(&operator, &query).await.unwrap();
    let ids: Vec<String> = second
        .records()
        .iter()
        .map(|row| cell_text(row.value().get("id")))
        .collect();
    assert_eq!(ids, ["3", "2"]);

    let found: Value = page.find(&operator, &"4".to_owned()).await.unwrap();
    assert_eq!(found["statements"][0]["count"], 3);
    assert_eq!(found["logs"][0]["message"], "stock below threshold");
    let gone = page.find(&operator, &"99".to_owned()).await;
    assert_eq!(gone.unwrap_err().kind(), ResourceErrorKind::NotFound);

    let html = view(&page, "4", operator.clone()).await;
    assert!(
        html.contains("FROM \"orders\"") || html.contains("FROM &quot;orders&quot;"),
        "{html}"
    );
    assert!(html.contains("stock below threshold"), "{html}");
    let listed = mount(&page, operator).await;
    assert!(
        listed.contains("req-5") && listed.contains("/orders/{id}"),
        "{listed}"
    );
}

#[tokio::test]
async fn people_other_than_operators_are_denied_the_list_and_the_detail() {
    let log = seeded(2);
    let page = page(&log);
    for outsider in [viewer("2", "ops"), viewer("1", "acme")] {
        let access = page.access(&outsider, None).await.unwrap();
        assert!(!access.allows(ResourceOperation::List));
        let one = page.access(&outsider, Some(&"1".to_owned())).await.unwrap();
        assert!(!one.allows(ResourceOperation::View));
        let listed = page
            .list(&outsider, &RequestsResource::table_defaults())
            .await;
        assert_eq!(listed.unwrap_err().kind(), ResourceErrorKind::Denied);
        let found = page.find(&outsider, &"1".to_owned()).await;
        assert_eq!(found.unwrap_err().kind(), ResourceErrorKind::Denied);
        let html = mount(&page, outsider.clone()).await;
        assert!(html.contains("data-status=\"403\""), "{html}");
        assert!(!html.contains("req-1"), "{html}");
        let detail = view(&page, "1", outsider).await;
        assert!(!detail.contains("req-1"), "{detail}");
    }
}

/// 还没有业务请求时是空态，不是错误；读取面不可用时是读取失败，不显示成空表。
#[tokio::test]
async fn an_empty_log_shows_the_empty_state_and_a_failing_one_an_error() {
    let empty = page(&FakeLog::default());
    let listed = empty
        .list(&operator(), &RequestsResource::table_defaults())
        .await
        .unwrap();
    assert!(listed.records().is_empty());
    let html = mount(&empty, operator()).await;
    let state = &html[html.find("class=\"kxed-empty\"").expect("empty state")..];
    assert!(state.contains("No requests yet"), "{html}");
    assert!(!html.contains("Nothing here yet"), "{html}");
    assert!(!html.contains("data-state=\"error\""), "{html}");
    let html = mount_zh(&empty, operator()).await;
    assert!(html.contains("还没有请求记录"), "{html}");
    assert!(html.contains("本进程最近处理的业务请求"), "{html}");

    let failing = page(&FakeLog {
        failing: true,
        ..FakeLog::default()
    });
    let listed = failing
        .list(&operator(), &RequestsResource::table_defaults())
        .await;
    assert_eq!(listed.unwrap_err().kind(), ResourceErrorKind::Failed);
    let html = mount(&failing, operator()).await;
    assert!(html.contains("data-state=\"error\""), "{html}");
}
