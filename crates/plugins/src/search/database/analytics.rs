use super::decode::CellKind;
use crate::analytics::{AnalyticsQuery, Comparison, Dimension, Interval, Metric};
use crate::seaorm::sea_orm::sea_query::{
    Alias, Expr, ExprTrait, Func, Order, Query, SelectStatement,
};
use crate::seaorm::SqlDialect;
use crate::search::condition::{column, filters_condition};
use crate::search::SortOrder;

/// 分组表达式只含字面量与列，不含绑定参数，SELECT 与 GROUP BY 中的同一表达式才能被数据库识别为相同。
/// 多取一行用来判断是否截断。
pub(super) fn build(dialect: SqlDialect, query: &AnalyticsQuery) -> SelectStatement {
    let source = query.source();
    let table = source.table();
    let mut condition = filters_condition(table, query.all_filters());
    if let Some(deleted_at) = source.soft_delete_column() {
        condition = condition.add(column(table, deleted_at).is_null());
    }
    let mut select = Query::select();
    select.from(Alias::new(table)).cond_where(condition);
    for dimension in query.dimensions() {
        let expression = dimension_expr(dialect, table, dimension);
        select.expr_as(expression.clone(), Alias::new(dimension.column_name()));
        select.add_group_by([expression]);
    }
    for metric in query.metrics() {
        select.expr_as(
            metric_expr(dialect, table, metric),
            Alias::new(metric.column_name()),
        );
    }
    for having in query.havings() {
        let metric = metric_expr(dialect, table, &having.metric);
        let value = Expr::val(having.value);
        select.and_having(match having.comparison {
            Comparison::Eq => metric.eq(value),
            Comparison::Gt => metric.gt(value),
            Comparison::Gte => metric.gte(value),
            Comparison::Lt => metric.lt(value),
            Comparison::Lte => metric.lte(value),
        });
    }
    for order in query.orders() {
        let direction = match order.order {
            SortOrder::Asc => Order::Asc,
            SortOrder::Desc => Order::Desc,
        };
        select.order_by(Alias::new(order.column.clone()), direction);
    }
    for dimension in query.dimensions() {
        select.order_by(Alias::new(dimension.column_name()), Order::Asc);
    }
    select.limit(u64::from(query.row_limit()) + 1);
    select
}

pub(super) fn cell_kinds(query: &AnalyticsQuery) -> Vec<(String, CellKind)> {
    let dimensions = query.dimensions().iter().map(|dimension| {
        let kind = match dimension {
            Dimension::Field(_) => CellKind::Any,
            Dimension::TimeBucket { .. } => CellKind::Text,
        };
        (dimension.column_name(), kind)
    });
    let metrics = query.metrics().iter().map(|metric| {
        let kind = match metric {
            Metric::Count | Metric::CountDistinct(_) => CellKind::Integer,
            _ => CellKind::Float,
        };
        (metric.column_name(), kind)
    });
    dimensions.chain(metrics).collect()
}

fn metric_expr(dialect: SqlDialect, table: &str, metric: &Metric) -> Expr {
    let float = Alias::new(match dialect {
        SqlDialect::Postgres => "DOUBLE PRECISION",
        SqlDialect::MySql | SqlDialect::TiDb => "DOUBLE",
        SqlDialect::Sqlite => "REAL",
    });
    match metric {
        Metric::Count => Expr::cust("COUNT(*)"),
        Metric::CountDistinct(field) => Func::count_distinct(column(table, field)).into(),
        Metric::Sum(field) => Func::sum(column(table, field)).cast_as(float),
        Metric::Avg(field) => Func::avg(column(table, field)).cast_as(float),
        Metric::Min(field) => Func::min(column(table, field)).cast_as(float),
        Metric::Max(field) => Func::max(column(table, field)).cast_as(float),
    }
}

fn dimension_expr(dialect: SqlDialect, table: &str, dimension: &Dimension) -> Expr {
    match dimension {
        Dimension::Field(field) => column(table, field),
        Dimension::TimeBucket { field, interval } => {
            time_bucket(dialect, column(table, field), *interval)
        }
    }
}

/// 输出统一为桶起点的 `YYYY-MM-DDTHH:MM:SSZ` 文本。PostgreSQL 要求 timestamptz 列；MySQL/TiDB 经 UNIX_TIMESTAMP 换算到 UTC，DATETIME 列按会话时区解释；SQLite 读 ISO 文本。
fn time_bucket(dialect: SqlDialect, value: Expr, interval: Interval) -> Expr {
    match dialect {
        SqlDialect::Postgres => Expr::cust_with_exprs(
            format!(
                "to_char(date_trunc('{}', $1 AT TIME ZONE 'UTC'), 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')",
                interval.as_str()
            ),
            [value],
        ),
        SqlDialect::MySql | SqlDialect::TiDb => {
            let utc = "TIMESTAMPADD(SECOND, FLOOR(UNIX_TIMESTAMP(?)), '1970-01-01 00:00:00')";
            let template = match interval {
                Interval::Minute => format!("DATE_FORMAT({utc}, '%Y-%m-%dT%H:%i:00Z')"),
                Interval::Hour => format!("DATE_FORMAT({utc}, '%Y-%m-%dT%H:00:00Z')"),
                Interval::Day => format!("DATE_FORMAT({utc}, '%Y-%m-%dT00:00:00Z')"),
                Interval::Month => format!("DATE_FORMAT({utc}, '%Y-%m-01T00:00:00Z')"),
                Interval::Week => format!(
                    "DATE_FORMAT(DATE_SUB({utc}, INTERVAL WEEKDAY({utc}) DAY), '%Y-%m-%dT00:00:00Z')"
                ),
            };
            let uses = template.matches('?').count();
            Expr::cust_with_exprs(template, std::iter::repeat_n(value, uses))
        }
        SqlDialect::Sqlite => {
            let template = match interval {
                Interval::Minute => "strftime('%Y-%m-%dT%H:%M:00Z', ?)",
                Interval::Hour => "strftime('%Y-%m-%dT%H:00:00Z', ?)",
                Interval::Day => "strftime('%Y-%m-%dT00:00:00Z', ?)",
                Interval::Week => "strftime('%Y-%m-%dT00:00:00Z', ?, 'weekday 0', '-6 days')",
                Interval::Month => "strftime('%Y-%m-01T00:00:00Z', ?)",
            };
            Expr::cust_with_exprs(template, [value])
        }
    }
}
