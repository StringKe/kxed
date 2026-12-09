use super::literal::{ident, number};
use super::sql::{direction, filter_conditions, where_clause};
use crate::analytics::{AnalyticsQuery, Comparison, Dimension, Interval, Metric};
use crate::search::SearchError;

/// SELECT 与 GROUP BY 使用同一段表达式文本；时间桶在 UTC 会话里按 `DATE_TRUNC` 截断，周以周一开始（会话固定 `week_start = 1`）。多取一行用来判断是否截断。
pub(crate) fn build(from: &str, query: &AnalyticsQuery) -> Result<String, SearchError> {
    let source = query.source();
    let mut conditions = filter_conditions(query.all_filters())?;
    if let Some(deleted_at) = source.soft_delete_column() {
        conditions.push(format!("{} IS NULL", ident(deleted_at)?));
    }
    let mut select = Vec::new();
    let mut group = Vec::new();
    for dimension in query.dimensions() {
        let expression = dimension_expr(dimension)?;
        select.push(format!(
            "{expression} AS {}",
            ident(&dimension.column_name())?
        ));
        group.push(expression);
    }
    for metric in query.metrics() {
        let expression = metric_expr(metric)?;
        select.push(format!("{expression} AS {}", ident(&metric.column_name())?));
    }
    let mut sql = format!(
        "SELECT {} FROM {from}{}",
        select.join(", "),
        where_clause(&conditions)
    );
    if !group.is_empty() {
        sql.push_str(&format!(" GROUP BY {}", group.join(", ")));
    }
    let mut having = Vec::new();
    for condition in query.havings() {
        let operator = match condition.comparison {
            Comparison::Eq => "=",
            Comparison::Gt => ">",
            Comparison::Gte => ">=",
            Comparison::Lt => "<",
            Comparison::Lte => "<=",
        };
        having.push(format!(
            "{} {operator} {}",
            metric_expr(&condition.metric)?,
            number(condition.value)?
        ));
    }
    if !having.is_empty() {
        sql.push_str(&format!(" HAVING {}", having.join(" AND ")));
    }
    let mut order = Vec::new();
    for item in query.orders() {
        order.push(format!(
            "{} {}",
            ident(&item.column)?,
            direction(item.order)
        ));
    }
    for dimension in query.dimensions() {
        order.push(format!("{} ASC", ident(&dimension.column_name())?));
    }
    if !order.is_empty() {
        sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
    }
    sql.push_str(&format!(" LIMIT {}", u64::from(query.row_limit()) + 1));
    Ok(sql)
}

fn dimension_expr(dimension: &Dimension) -> Result<String, SearchError> {
    Ok(match dimension {
        Dimension::Field(field) => ident(field)?,
        Dimension::TimeBucket { field, interval } => format!(
            "DATE_TRUNC({}, CAST({} AS TIMESTAMP))",
            unit(*interval),
            ident(field)?
        ),
    })
}

fn unit(interval: Interval) -> &'static str {
    match interval {
        Interval::Minute => "MINUTE",
        Interval::Hour => "HOUR",
        Interval::Day => "DAY",
        Interval::Week => "WEEK",
        Interval::Month => "MONTH",
    }
}

/// 数值聚合统一转 DOUBLE，结果与其他引擎一样是浮点数；COUNT 保持整数。
fn metric_expr(metric: &Metric) -> Result<String, SearchError> {
    Ok(match metric {
        Metric::Count => "COUNT(*)".to_owned(),
        Metric::CountDistinct(field) => format!("COUNT(DISTINCT {})", ident(field)?),
        Metric::Sum(field) => format!("CAST(SUM({}) AS DOUBLE)", ident(field)?),
        Metric::Avg(field) => format!("CAST(AVG({}) AS DOUBLE)", ident(field)?),
        Metric::Min(field) => format!("CAST(MIN({}) AS DOUBLE)", ident(field)?),
        Metric::Max(field) => format!("CAST(MAX({}) AS DOUBLE)", ident(field)?),
    })
}
