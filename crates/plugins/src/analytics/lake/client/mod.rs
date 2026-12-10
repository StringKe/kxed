//! TiDB Cloud Lake HTTP 查询协议：`POST /v1/query` 提交，跟随 `next_uri` 取页，取完后访问 `final_uri`，提前停止时访问 `kill_uri`，都在服务端释放查询资源。

mod kill;
mod wire;

pub(crate) use wire::ResultSet;

use super::dsn::Endpoint;
use crate::search::http::{HttpClient, Reply};
use crate::search::SearchError;
use kill::KillGuard;
use kxed_utils::log_gate::LogWindow;
use reqwest::header::HeaderValue;
use reqwest::{Method, RequestBuilder, StatusCode};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use wire::{page_path, ErrorBody, Pagination, QueryRequest, QueryResponse, Session};

const ENGINE: &str = "lake";
const HEADER_WAREHOUSE: &str = "X-DATABEND-WAREHOUSE";
const HEADER_TENANT: &str = "X-DATABEND-TENANT";
const HEADER_STICKY_NODE: &str = "X-DATABEND-STICKY-NODE";
/// 服务端单次长轮询的等待上限；总时长由调用方的 deadline 约束。
const WAIT_TIME_SECS: u64 = 5;
/// 连接与单次请求的上限，实际请求再按剩余 deadline 收紧。
const REQUEST_CEILING: Duration = Duration::from_secs(300);

#[derive(Clone)]
pub(crate) struct LakeClient {
    http: HttpClient,
    warehouse: Option<String>,
    tenant: Option<String>,
    session: Session,
}

impl LakeClient {
    /// 会话固定 PostgreSQL 方言（双引号是标识符）、UTC 时区与周一起始周，与 SQL 生成和时间分桶的假设一致；服务端执行时长同样受 `timeout` 约束。
    pub(crate) fn new(endpoint: Endpoint, timeout: Duration) -> Result<Self, SearchError> {
        let headers = [&endpoint.warehouse, &endpoint.tenant];
        if headers
            .into_iter()
            .flatten()
            .any(|value| HeaderValue::from_str(value).is_err())
        {
            return Err(SearchError::invalid(
                "lake warehouse and tenant must be valid header text",
            ));
        }
        let http = HttpClient::new(ENGINE, &endpoint.base, endpoint.auth, REQUEST_CEILING)?;
        let mut settings = BTreeMap::new();
        settings.insert("sql_dialect", "PostgreSQL".to_owned());
        settings.insert("timezone", "UTC".to_owned());
        settings.insert("week_start", "1".to_owned());
        settings.insert("format_null_as_str", "0".to_owned());
        let mut client = Self {
            http,
            warehouse: endpoint.warehouse,
            tenant: endpoint.tenant,
            session: Session {
                database: endpoint.database,
                role: endpoint.role,
                settings,
            },
        };
        client.set_timeout(timeout);
        Ok(client)
    }

    pub(crate) fn set_timeout(&mut self, timeout: Duration) {
        let seconds = timeout.as_secs().max(1).to_string();
        self.session
            .settings
            .insert("max_execute_time_in_seconds", seconds);
    }

    /// 最多取回 `max_rows` 行；还有后续页时 kill 查询。`timeout` 覆盖提交与全部翻页，超时同样 kill 查询并返回 `Unavailable`。
    pub(crate) async fn query(
        &self,
        sql: &str,
        max_rows: usize,
        timeout: Duration,
    ) -> Result<ResultSet, SearchError> {
        let deadline = Instant::now() + timeout;
        let request = QueryRequest {
            sql,
            session: &self.session,
            pagination: Pagination {
                wait_time_secs: WAIT_TIME_SECS.min(timeout.as_secs().max(1)),
            },
        };
        let builder = self.builder(Method::POST, "v1/query", None, deadline)?;
        let mut page = self.page(builder.json(&request), "query").await?;
        let node = page.node_id.clone();
        let final_uri = page.final_uri.clone();
        let kill_uri = page.kill_uri.clone();
        let mut guard = KillGuard {
            client: self,
            kill: kill_uri.clone(),
            node: node.clone(),
        };
        let mut columns = Vec::new();
        let mut rows = Vec::new();
        let mut finalized = false;
        loop {
            if let Some(error) = &page.error {
                guard.release(final_uri.as_deref()).await;
                return Err(query_failed(error.code));
            }
            if page.state == "Failed" {
                guard.release(final_uri.as_deref()).await;
                return Err(SearchError::Engine("lake query failed".to_owned()));
            }
            if columns.is_empty() && !page.schema.is_empty() {
                columns = std::mem::take(&mut page.schema);
            }
            rows.append(&mut page.data);
            let Some(next) = page.next_uri.take() else {
                break;
            };
            if rows.len() >= max_rows {
                // 最后一页之后 next_uri 就是 final_uri，此时结果已取完，正常释放而不是 kill。
                let last = final_uri.as_deref() == Some(next.as_str());
                let release = if last { &final_uri } else { &kill_uri };
                guard.release(release.as_deref()).await;
                finalized = true;
                break;
            }
            if Instant::now() >= deadline {
                guard.release(kill_uri.as_deref()).await;
                static GATE: LogWindow = LogWindow::default_window();
                if let Some(suppressed) = GATE.admit_now() {
                    tracing::warn!(
                        engine = ENGINE,
                        suppressed,
                        "lake query exceeded its deadline"
                    );
                }
                return Err(SearchError::Unavailable);
            }
            let path = match page_path(&next) {
                Ok(path) => path,
                Err(error) => {
                    guard.release(kill_uri.as_deref()).await;
                    return Err(error);
                }
            };
            finalized = final_uri.as_deref() == Some(next.as_str());
            let builder = self.builder(Method::GET, path, node.as_deref(), deadline)?;
            page = match self.page(builder, "query page").await {
                Ok(page) => page,
                Err(error) => {
                    guard.release(kill_uri.as_deref()).await;
                    return Err(error);
                }
            };
        }
        if !finalized {
            guard.release(final_uri.as_deref()).await;
        }
        guard.kill = None;
        rows.truncate(max_rows);
        Ok(ResultSet { columns, rows })
    }

    fn builder(
        &self,
        method: Method,
        path: &str,
        node: Option<&str>,
        deadline: Instant,
    ) -> Result<RequestBuilder, SearchError> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let mut builder = self
            .http
            .request(method, path)?
            .timeout(remaining.max(Duration::from_millis(1)));
        if let Some(warehouse) = &self.warehouse {
            builder = builder.header(HEADER_WAREHOUSE, warehouse);
        }
        if let Some(tenant) = &self.tenant {
            builder = builder.header(HEADER_TENANT, tenant);
        }
        if let Some(node) = node {
            builder = builder.header(HEADER_STICKY_NODE, node);
        }
        Ok(builder)
    }

    async fn page(
        &self,
        builder: RequestBuilder,
        operation: &'static str,
    ) -> Result<QueryResponse, SearchError> {
        match self.http.raw::<QueryResponse>(builder, operation).await? {
            Reply::Ok(page) => Ok(page),
            Reply::NotFound => Err(self.http.status_error(operation, StatusCode::NOT_FOUND)),
            Reply::Conflict => Err(self.http.status_error(operation, StatusCode::CONFLICT)),
            Reply::Status(status, body) => {
                let error = self.http.status_error(operation, status);
                if error == SearchError::Unavailable {
                    return Err(error);
                }
                Err(match serde_json::from_str::<ErrorBody>(&body) {
                    Ok(body) => SearchError::Engine(format!(
                        "lake {operation} returned {} with error code {}",
                        status.as_u16(),
                        body.error.code
                    )),
                    Err(_) => error,
                })
            }
        }
    }
}

fn query_failed(code: u32) -> SearchError {
    static GATE: LogWindow = LogWindow::default_window();
    if let Some(suppressed) = GATE.admit_now() {
        tracing::warn!(engine = ENGINE, code, suppressed, "lake rejected a query");
    }
    SearchError::Engine(format!("lake query failed with error code {code}"))
}
