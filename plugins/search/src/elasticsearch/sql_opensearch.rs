use super::sql::{plain_param, OpenCursor, SqlPage, SqlRows, FETCH_SIZE};
use super::Cluster;
use crate::{FilterValue, SearchError};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};

const OS_SQL: &str = "_plugins/_sql?format=jdbc";
const OS_CLOSE: &str = "_plugins/_sql/close";
const LIMITS: &str = "_cluster/settings?include_defaults=true&filter_path=*.plugins.query.size_limit,*.plugins.query.buckets";

/// OpenSearch SQL plugin 的 jdbc 回包；带 `AS` 的列名在 `alias` 里，`total` 与 `size` 都只是本页行数。
#[derive(Deserialize)]
struct JdbcPage {
    #[serde(default)]
    schema: Vec<JdbcColumn>,
    #[serde(default)]
    datarows: Vec<Vec<Value>>,
    #[serde(default)]
    cursor: Option<String>,
}

#[derive(Deserialize)]
struct JdbcColumn {
    name: String,
    #[serde(default)]
    alias: Option<String>,
}

impl SqlPage for JdbcPage {
    fn into_rows(self) -> (Vec<Vec<Value>>, Option<String>) {
        (self.datarows, self.cursor)
    }
}

impl Cluster {
    /// 先不带 `fetch_size` 查询：聚合查询带上它会退回旧引擎、只回 200 组且无 cursor。回包带 cursor 说明是可分页查询且超过
    /// `plugins.query.size_limit`，这个 cursor 同样止于该上限，改用 `fetch_size` 重查才能翻过它（带 LIMIT 时仍止于上限）。
    pub(super) async fn opensearch_sql(
        &self,
        sql: &str,
        params: &[FilterValue],
        limit: u32,
    ) -> Result<SqlRows, SearchError> {
        let parameters = params
            .iter()
            .map(typed_param)
            .collect::<Result<Vec<_>, _>>()?;
        let mut body = json!({ "query": sql });
        if !parameters.is_empty() {
            body["parameters"] = json!(parameters);
        }
        let first = self.sql_page::<JdbcPage>(OS_SQL, &body).await?;
        let names = first
            .schema
            .iter()
            .map(|column| column.alias.clone().unwrap_or_else(|| column.name.clone()))
            .collect();
        let rows = match first.cursor.filter(|cursor| !cursor.is_empty()) {
            Some(cursor) => {
                OpenCursor {
                    http: self.http.clone(),
                    close: OS_CLOSE,
                    cursor: Some(cursor),
                }
                .close()
                .await;
                body["fetch_size"] = json!(FETCH_SIZE.min(limit + 1));
                let paged = self.sql_page::<JdbcPage>(OS_SQL, &body).await?;
                self.follow(OS_SQL, OS_CLOSE, paged, limit).await?
            }
            None => first.datarows,
        };
        // 带 LIMIT 的翻页与无 cursor 的回包都恰好止于集群上限；恰好等于上限的完整结果同样报告为截断。
        let capped = !rows.is_empty()
            && rows.len() <= limit as usize
            && rows.len() == self.row_cap().await?;
        Ok(SqlRows {
            names,
            rows,
            capped,
        })
    }

    /// 截断后的行数是 `min(size_limit, buckets)`；读不到集群设置时无法判断是否截断，返回错误而不是猜测。
    async fn row_cap(&self) -> Result<usize, SearchError> {
        let settings = self
            .http
            .json::<Value, Value>(Method::GET, LIMITS, None::<&Value>, "sql limits")
            .await?
            .ok(&self.http, "sql limits")?;
        ["size_limit", "buckets"]
            .into_iter()
            .map(|key| setting(&settings, key))
            .collect::<Option<Vec<_>>>()
            .and_then(|capabilities| capabilities.into_iter().min())
            .ok_or_else(|| SearchError::Engine("opensearch SQL row limits are unreadable".into()))
    }
}

/// 生效值的优先级是 transient、persistent、defaults。
fn setting(settings: &Value, key: &str) -> Option<usize> {
    ["transient", "persistent", "defaults"]
        .into_iter()
        .find_map(|layer| {
            settings
                .pointer(&format!("/{layer}/plugins/query/{key}"))?
                .as_str()?
                .parse()
                .ok()
        })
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
