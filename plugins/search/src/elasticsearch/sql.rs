use super::{Cluster, Flavor};
use crate::analytics::guard::read_only_statement;
use crate::http::HttpClient;
use crate::log_gate::LogGate;
use crate::{
    AnalyticsRows, ColumnMeta, ColumnRole, FilterValue, RawQuery, SearchError, MAX_ANALYTICS_ROWS,
};
use kxed_plugin_seaorm::SqlDialect;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};

const FETCH_SIZE: u32 = 1_000;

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

/// OpenSearch SQL plugin 的 jdbc 回包；带 `AS` 的列名在 `alias` 里。
#[derive(Deserialize)]
struct JdbcPage {
    #[serde(default)]
    schema: Vec<JdbcColumn>,
    #[serde(default)]
    datarows: Vec<Vec<Value>>,
}

#[derive(Deserialize)]
struct JdbcColumn {
    name: String,
    #[serde(default)]
    alias: Option<String>,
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
        let (names, mut rows) = match self.flavor {
            Flavor::Elasticsearch => self.es_sql(sql, query.params(), limit).await?,
            Flavor::OpenSearch => self.opensearch_sql(sql, query.params()).await?,
        };
        let truncated = rows.len() > limit as usize;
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

    /// 按 cursor 翻页直到多取一行或结果耗尽，提前停止、翻页出错或调用方取消时都关闭 cursor 释放集群端上下文。
    async fn es_sql(
        &self,
        sql: &str,
        params: &[FilterValue],
        limit: u32,
    ) -> Result<(Vec<String>, Vec<Vec<Value>>), SearchError> {
        let params = params
            .iter()
            .map(plain_param)
            .collect::<Result<Vec<_>, _>>()?;
        let mut body = json!({
            "query": sql,
            "params": params,
            "fetch_size": FETCH_SIZE.min(limit + 1),
        });
        let mut names = Vec::new();
        let mut rows = Vec::new();
        let mut open = OpenCursor {
            http: self.http.clone(),
            cursor: None,
        };
        loop {
            let reply = self
                .http
                .json::<Value, EsPage>(Method::POST, "_sql?format=json", Some(&body), "sql")
                .await?;
            let page = reply.ok(&self.http, "sql")?;
            if names.is_empty() {
                names = page.columns.into_iter().map(|column| column.name).collect();
            }
            rows.extend(page.rows);
            open.cursor = page.cursor.filter(|cursor| !cursor.is_empty());
            let Some(cursor) = open.cursor.clone() else {
                break;
            };
            if rows.len() > limit as usize {
                open.close().await;
                break;
            }
            body = json!({ "cursor": cursor });
        }
        Ok((names, rows))
    }

    /// 不传 `fetch_size`：OpenSearch 只对无聚合查询分页，返回行数受 `plugins.query.size_limit` 约束。
    async fn opensearch_sql(
        &self,
        sql: &str,
        params: &[FilterValue],
    ) -> Result<(Vec<String>, Vec<Vec<Value>>), SearchError> {
        let parameters = params
            .iter()
            .map(typed_param)
            .collect::<Result<Vec<_>, _>>()?;
        let mut body = json!({ "query": sql });
        if !parameters.is_empty() {
            body["parameters"] = json!(parameters);
        }
        let reply = self
            .http
            .json::<Value, JdbcPage>(
                Method::POST,
                "_plugins/_sql?format=jdbc",
                Some(&body),
                "sql",
            )
            .await?;
        let page = reply.ok(&self.http, "sql")?;
        let names = page
            .schema
            .into_iter()
            .map(|column| column.alias.unwrap_or(column.name))
            .collect();
        Ok((names, page.datarows))
    }
}

/// 结果耗尽时集群自行释放 cursor；其余情况未显式关闭就被 drop（翻页出错、调用方取消）时在当前 runtime 上补发关闭。
struct OpenCursor {
    http: HttpClient,
    cursor: Option<String>,
}

impl OpenCursor {
    async fn close(&mut self) {
        if let Some(cursor) = self.cursor.take() {
            close_cursor(&self.http, cursor).await;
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
        runtime.spawn(async move { close_cursor(&http, cursor).await });
    }
}

/// 关闭失败不影响已取到的行：集群在 `page_timeout` 无访问后自行回收。
async fn close_cursor(http: &HttpClient, cursor: String) {
    let body = json!({ "cursor": cursor });
    let closed = match http
        .json::<Value, Value>(Method::POST, "_sql/close", Some(&body), "sql close")
        .await
    {
        Ok(reply) => reply.ok(http, "sql close").is_ok(),
        Err(_) => false,
    };
    if !closed {
        static GATE: LogGate = LogGate::new();
        if let Some(suppressed) = GATE.admit() {
            tracing::warn!(
                engine = http.engine(),
                suppressed,
                "search engine could not close a SQL cursor"
            );
        }
    }
}

fn plain_param(value: &FilterValue) -> Result<Value, SearchError> {
    super::query::filter_value(value)
}

fn typed_param(value: &FilterValue) -> Result<Value, SearchError> {
    let kind = match value {
        FilterValue::Bool(_) => "boolean",
        FilterValue::Int(_) => "long",
        FilterValue::Float(_) => "double",
        FilterValue::Text(_) => "string",
    };
    Ok(json!({"type": kind, "value": plain_param(value)?}))
}
