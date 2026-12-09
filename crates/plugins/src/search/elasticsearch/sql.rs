use super::{Cluster, Flavor};
use crate::seaorm::SqlDialect;
use crate::analytics::guard::read_only_statement;
use crate::analytics::{AnalyticsRows, ColumnMeta, ColumnRole, RawQuery, MAX_ANALYTICS_ROWS};
use crate::search::http::HttpClient;
use crate::search::{FilterValue, SearchError};
use kxed_utils::log_gate::LogWindow;
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

pub(super) const FETCH_SIZE: u32 = 1_000;
const ES_SQL: &str = "_sql?format=json";
const ES_CLOSE: &str = "_sql/close";

/// Elasticsearch `_sql?format=json` 的回包；后续页只有 `rows` 与 `cursor`。
#[derive(Deserialize)]
struct EsPage {
    #[serde(default)]
    columns: Vec<EsColumn>,
    #[serde(default)]
    rows: Vec<Vec<Value>>,
    #[serde(default)]
    cursor: Option<String>,
}

#[derive(Deserialize)]
struct EsColumn {
    name: String,
}

/// 一页 SQL 回包里的行与续页 cursor。
pub(super) trait SqlPage: DeserializeOwned {
    fn into_rows(self) -> (Vec<Vec<Value>>, Option<String>);
}

impl SqlPage for EsPage {
    fn into_rows(self) -> (Vec<Vec<Value>>, Option<String>) {
        (self.rows, self.cursor)
    }
}

/// 列名与取回的行；`capped` 表示服务端上限截掉了行，与是否多取到一行无关。
pub(super) struct SqlRows {
    pub(super) names: Vec<String>,
    pub(super) rows: Vec<Vec<Value>>,
    pub(super) capped: bool,
}

impl Cluster {
    /// SQL 接口本身只读，仍先过 crate 的只读词法检查，占位符写 `?`。
    pub(crate) async fn raw(&self, query: &RawQuery) -> Result<AnalyticsRows, SearchError> {
        let limit = query.row_limit();
        if limit == 0 || limit > MAX_ANALYTICS_ROWS {
            return Err(SearchError::invalid(format!(
                "raw limit must be between 1 and {MAX_ANALYTICS_ROWS}"
            )));
        }
        let sql = read_only_statement(query.sql(), SqlDialect::Postgres)?;
        let SqlRows {
            names,
            mut rows,
            capped,
        } = match self.flavor {
            Flavor::Elasticsearch => self.es_sql(sql, query.params(), limit).await?,
            Flavor::OpenSearch => self.opensearch_sql(sql, query.params(), limit).await?,
        };
        let truncated = capped || rows.len() > limit as usize;
        rows.truncate(limit as usize);
        Ok(AnalyticsRows {
            columns: names
                .into_iter()
                .map(|name| ColumnMeta {
                    name,
                    role: ColumnRole::Raw,
                })
                .collect(),
            rows,
            truncated,
        })
    }

    async fn es_sql(
        &self,
        sql: &str,
        params: &[FilterValue],
        limit: u32,
    ) -> Result<SqlRows, SearchError> {
        let params = params
            .iter()
            .map(plain_param)
            .collect::<Result<Vec<_>, _>>()?;
        let body = json!({
            "query": sql,
            "params": params,
            "fetch_size": FETCH_SIZE.min(limit + 1),
        });
        let first = self.sql_page::<EsPage>(ES_SQL, &body).await?;
        let names = first
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect();
        let rows = self.follow(ES_SQL, ES_CLOSE, first, limit).await?;
        Ok(SqlRows {
            names,
            rows,
            capped: false,
        })
    }

    pub(super) async fn sql_page<P: SqlPage>(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<P, SearchError> {
        self.http
            .json::<Value, P>(Method::POST, path, Some(body), "sql")
            .await?
            .ok(&self.http, "sql")
    }

    /// 按 cursor 翻页直到多取一行或结果耗尽，提前停止、翻页出错或调用方取消时都关闭 cursor 释放集群端上下文。
    /// 每页 `FETCH_SIZE` 行时取够 `limit + 1` 行至多 `limit / FETCH_SIZE + 2` 页（含首页），超过页数或空页且 cursor 未推进按引擎错误返回。
    pub(super) async fn follow<P: SqlPage>(
        &self,
        path: &str,
        close: &'static str,
        first: P,
        limit: u32,
    ) -> Result<Vec<Vec<Value>>, SearchError> {
        let (mut rows, cursor) = first.into_rows();
        let mut open = OpenCursor {
            http: self.http.clone(),
            close,
            cursor: cursor.filter(|cursor| !cursor.is_empty()),
        };
        let max_pages = limit / FETCH_SIZE + 2;
        let mut pages = 1;
        while let Some(cursor) = open.cursor.clone() {
            if rows.len() > limit as usize {
                open.close().await;
                break;
            }
            if pages >= max_pages {
                open.close().await;
                return Err(self.stalled(format!("did not finish within {max_pages} pages")));
            }
            let page = self
                .sql_page::<P>(path, &json!({ "cursor": cursor }))
                .await?;
            pages += 1;
            let (more, next) = page.into_rows();
            let next = next.filter(|cursor| !cursor.is_empty());
            if more.is_empty() && next.as_deref() == Some(cursor.as_str()) {
                open.close().await;
                return Err(self.stalled("returned an empty page without advancing".to_owned()));
            }
            rows.extend(more);
            open.cursor = next;
        }
        Ok(rows)
    }

    fn stalled(&self, reason: String) -> SearchError {
        SearchError::Engine(format!("{} SQL cursor {reason}", self.http.engine()))
    }
}

/// 结果耗尽时集群自行释放 cursor；其余情况未显式关闭就被 drop（翻页出错、调用方取消）时在当前 runtime 上补发关闭。
pub(super) struct OpenCursor {
    pub(super) http: HttpClient,
    pub(super) close: &'static str,
    pub(super) cursor: Option<String>,
}

impl OpenCursor {
    /// 关闭请求完成后才清空 cursor：途中被取消时由 Drop 补发。
    pub(super) async fn close(&mut self) {
        if let Some(cursor) = self.cursor.clone() {
            close_cursor(&self.http, self.close, cursor).await;
            self.cursor = None;
        }
    }
}

impl Drop for OpenCursor {
    fn drop(&mut self) {
        let Some(cursor) = self.cursor.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let http = self.http.clone();
        let close = self.close;
        runtime.spawn(async move { close_cursor(&http, close, cursor).await });
    }
}

/// 关闭失败不影响已取到的行：集群在 `page_timeout` 无访问后自行回收。
async fn close_cursor(http: &HttpClient, path: &str, cursor: String) {
    let body = json!({ "cursor": cursor });
    let closed = match http
        .json::<Value, Value>(Method::POST, path, Some(&body), "sql close")
        .await
    {
        Ok(reply) => reply.ok(http, "sql close").is_ok(),
        Err(_) => false,
    };
    if !closed {
        static GATE: LogWindow = LogWindow::default_window();
        if let Some(suppressed) = GATE.admit_now() {
            tracing::warn!(
                engine = http.engine(),
                suppressed,
                "search engine could not close a SQL cursor"
            );
        }
    }
}

pub(super) fn plain_param(value: &FilterValue) -> Result<Value, SearchError> {
    super::query::filter_value(value)
}
