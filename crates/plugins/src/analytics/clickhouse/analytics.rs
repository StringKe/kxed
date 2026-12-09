use super::client::{self, Params};
use super::columns::ident;
use super::filter::conditions;
use super::ClickHouseEngine;
use crate::seaorm::SqlDialect;
use crate::analytics::guard::read_only_statement;
use crate::analytics::{
    AnalyticsQuery, AnalyticsRows, ColumnMeta, ColumnRole, Comparison, Dimension, Interval, Metric,
    RawQuery, MAX_ANALYTICS_ROWS,
};
use crate::search::{FilterValue, SearchError, SortOrder};

/// 桶起点先转成 UTC 的 DateTime，再格式化为 RFC 3339 文本；列本身声明为 UTC 时区。
const BUCKET_FORMAT: &str = "'%Y-%m-%dT%H:%i:%SZ', 'UTC'";

impl ClickHouseEngine {
    pub(super) async fn run_analytics(
        &self,
        query: &AnalyticsQuery,
    ) -> Result<AnalyticsRows, SearchError> {
        query.validate(MAX_ANALYTICS_ROWS)?;
        let source = query.source();
        let table = self.table(source.index())?;
        let mut params = Params::default();
        let predicate = conditions(source, query.all_filters(), &mut params)?.join(" AND ");
        let mut select = Vec::new();
        let mut group = Vec::new();
        for dimension in query.dimensions() {
            let alias = ident(&dimension.column_name())?;
            select.push(format!("{} AS {alias}", dimension_expr(dimension)?));
            group.push(alias);
        }
        for metric in query.metrics() {
            let alias = ident(&metric.column_name())?;
            select.push(format!("{} AS {alias}", metric_expr(metric)?));
        }
        let mut sql = format!(
            "SELECT {} FROM {table} FINAL WHERE {predicate}",
            select.join(", ")
        );
        if !group.is_empty() {
            sql.push_str(&format!(" GROUP BY {}", group.join(", ")));
        }
        let mut having = Vec::new();
        for condition in query.havings() {
            if !condition.value.is_finite() {
                return Err(SearchError::invalid("a having value must be finite"));
            }
            let operator = match condition.comparison {
                Comparison::Eq => "=",
                Comparison::Gt => ">",
                Comparison::Gte => ">=",
                Comparison::Lt => "<",
                Comparison::Lte => "<=",
            };
            let value = params.bind("Float64", &condition.value.to_string());
            having.push(format!(
                "{} {operator} {value}",
                metric_expr(&condition.metric)?
            ));
        }
        if !having.is_empty() {
            sql.push_str(&format!(" HAVING {}", having.join(" AND ")));
        }
        let mut order = Vec::new();
        for requested in query.orders() {
            let direction = match requested.order {
                SortOrder::Asc => "ASC",
                SortOrder::Desc => "DESC",
            };
            order.push(format!("{} {direction}", ident(&requested.column)?));
        }
        order.extend(group.iter().map(|alias| format!("{alias} ASC")));
        if !order.is_empty() {
            sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
        }
        let limit = query.row_limit() as usize;
        sql.push_str(&format!(" LIMIT {}", limit + 1));
        let mut rows = self
            .select(source.index(), sql, params, "analytics")
            .await?
            .rows;
        let truncated = rows.len() > limit;
        rows.truncate(limit);
        Ok(AnalyticsRows {
            columns: AnalyticsRows::columns_of(query),
            rows,
            truncated,
        })
    }

    /// `readonly=1` 让服务端拒绝写入、DDL、改设置与需要临时表权限的表函数（如 `url`、`file`）；词法预检只是先挡掉明显的写语句。占位符写作 `{p1:Type}`，按绑定顺序从 1 编号。
    pub(super) async fn run_raw(&self, query: &RawQuery) -> Result<AnalyticsRows, SearchError> {
        let limit = query.row_limit();
        if limit == 0 || limit > MAX_ANALYTICS_ROWS {
            return Err(SearchError::invalid(format!(
                "raw limit must be between 1 and {MAX_ANALYTICS_ROWS}"
            )));
        }
        let sql = read_only_statement(query.sql(), SqlDialect::Postgres)?;
        let mut params = Params::default();
        for (position, value) in query.params().iter().enumerate() {
            params.named(&format!("p{}", position + 1), &raw_value(value)?);
        }
        // 服务端多算一行判断截断后停止，语句没写 `LIMIT` 时其余结果不经网络进入进程内存。
        let mut pairs = vec![
            ("max_result_rows".to_owned(), (limit + 1).to_string()),
            ("result_overflow_mode".to_owned(), "break".to_owned()),
        ];
        pairs.extend(super::read_only_settings("1"));
        pairs.push(("database".to_owned(), self.database.clone()));
        pairs.extend(params.into_pairs());
        let text = self
            .send(
                pairs,
                format!("{sql}\nFORMAT JSONCompact"),
                client::RAW_QUERY,
            )
            .await?;
        let decoded = client::decode(&text, client::RAW_QUERY)?;
        let limit = limit as usize;
        let truncated = decoded.rows.len() > limit;
        let mut rows = decoded.rows;
        rows.truncate(limit);
        Ok(AnalyticsRows {
            columns: decoded
                .names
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
}

fn raw_value(value: &FilterValue) -> Result<String, SearchError> {
    Ok(match value {
        FilterValue::Bool(flag) => flag.to_string(),
        FilterValue::Int(number) => number.to_string(),
        FilterValue::Float(number) if number.is_finite() => number.to_string(),
        FilterValue::Float(_) => return Err(SearchError::invalid("raw parameters must be finite")),
        FilterValue::Text(text) => text.clone(),
    })
}

/// 空集合上 `-OrNull` 返回 null，与 SQL 聚合语义一致；数值指标统一转成 Float64。
fn metric_expr(metric: &Metric) -> Result<String, SearchError> {
    Ok(match metric {
        Metric::Count => "toInt64(count())".to_owned(),
        Metric::CountDistinct(field) => format!("toInt64(uniqExact({}))", ident(field)?),
        Metric::Sum(field) => format!("toFloat64(sumOrNull({}))", ident(field)?),
        Metric::Avg(field) => format!("toFloat64(avgOrNull({}))", ident(field)?),
        Metric::Min(field) => format!("toFloat64(minOrNull({}))", ident(field)?),
        Metric::Max(field) => format!("toFloat64(maxOrNull({}))", ident(field)?),
    })
}

fn dimension_expr(dimension: &Dimension) -> Result<String, SearchError> {
    Ok(match dimension {
        Dimension::Field(field) => ident(field)?,
        Dimension::TimeBucket { field, interval } => {
            let column = ident(field)?;
            let start = match interval {
                Interval::Minute => format!("toStartOfMinute({column})"),
                Interval::Hour => format!("toStartOfHour({column})"),
                Interval::Day => format!("toStartOfDay({column})"),
                Interval::Week => format!("toMonday({column})"),
                Interval::Month => format!("toStartOfMonth({column})"),
            };
            format!("formatDateTime(toDateTime({start}, 'UTC'), {BUCKET_FORMAT})")
        }
    })
}
