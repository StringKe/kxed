use crate::seaorm::sea_orm::sea_query::{
    Alias, Condition, Expr, ExprTrait, Func, LikeExpr, Order, Query, SelectStatement,
};
use crate::seaorm::SqlDialect;
use crate::search::condition::{column, filters_condition};
use crate::search::{IndexSchema, SearchError, SearchRequest, SortOrder};

pub(super) const KEY_ALIAS: &str = "kxed_search_key";
pub(super) const TOTAL_ALIAS: &str = "kxed_search_total";
const LIKE_ESCAPE: char = '!';

pub(super) struct Statements {
    pub(super) page: SelectStatement,
    pub(super) count: SelectStatement,
}

/// 列名都来自 `IndexSchema` 白名单并经 sea-query 引用，查询文本与过滤值一律绑定为参数。
pub(super) fn build(
    dialect: SqlDialect,
    text_search_config: &str,
    tidb_full_text: bool,
    schema: &IndexSchema,
    request: &SearchRequest,
) -> Result<Statements, SearchError> {
    let table = schema.table();
    let mut condition = filters_condition(table, request.all_filters());
    if let Some(deleted_at) = schema.soft_delete_column() {
        condition = condition.add(column(table, deleted_at).is_null());
    }
    let mut relevance = None;
    let text = request.query_text();
    if !text.is_empty() {
        let fields = schema.searchable_fields();
        if fields.is_empty() {
            return Err(SearchError::invalid(format!(
                "index {} declares no searchable fields",
                schema.index()
            )));
        }
        let (matched, rank) = match dialect {
            SqlDialect::Postgres => postgres(table, fields, text_search_config, text),
            SqlDialect::MySql => mysql(table, fields, text),
            SqlDialect::TiDb if tidb_full_text => super::tidb_fts::matching(table, fields, text),
            SqlDialect::TiDb | SqlDialect::Sqlite => (like(table, fields, text), None),
        };
        condition = condition.add(matched);
        relevance = rank;
    }

    let mut page = Query::select();
    page.expr_as(
        column(table, schema.key()).cast_as(Alias::new(text_type(dialect))),
        Alias::new(KEY_ALIAS),
    )
    .from(Alias::new(table))
    .cond_where(condition.clone());
    for sort in request.sorts() {
        let order = match sort.order {
            SortOrder::Asc => Order::Asc,
            SortOrder::Desc => Order::Desc,
        };
        page.order_by_expr(column(table, &sort.field), order);
    }
    if let Some(rank) = relevance {
        page.order_by_expr(rank, Order::Desc);
    }
    page.order_by_expr(column(table, schema.key()), Order::Asc)
        .limit(u64::from(request.limit()))
        .offset(u64::from(request.offset()));

    let mut count = Query::select();
    count
        .expr_as(Expr::cust("COUNT(*)"), Alias::new(TOTAL_ALIAS))
        .from(Alias::new(table))
        .cond_where(condition);
    Ok(Statements { page, count })
}

fn text_type(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::MySql | SqlDialect::TiDb => "CHAR",
        SqlDialect::Postgres | SqlDialect::Sqlite => "TEXT",
    }
}

/// 文本搜索配置以参数绑定再转成 regconfig，配置名不进入 SQL 文本。
fn postgres(table: &str, fields: &[String], config: &str, text: &str) -> (Expr, Option<Expr>) {
    let placeholders: Vec<String> = (0..fields.len())
        .map(|index| format!("${}", index + 2))
        .collect();
    let mut document_parts = vec![Expr::val(config.to_owned())];
    document_parts.extend(fields.iter().map(|field| column(table, field)));
    let document = Expr::cust_with_exprs(
        format!(
            "to_tsvector(CAST($1 AS regconfig), concat_ws(' ', {}))",
            placeholders.join(", ")
        ),
        document_parts,
    );
    let query = Expr::cust_with_exprs(
        "plainto_tsquery(CAST($1 AS regconfig), $2)",
        [Expr::val(config.to_owned()), Expr::val(text.to_owned())],
    );
    let matched = Expr::cust_with_exprs("$1 @@ $2", [document.clone(), query.clone()]);
    let rank = Expr::cust_with_exprs("ts_rank($1, $2)", [document, query]);
    (matched, Some(rank))
}

/// MATCH 的列清单必须与一个 FULLTEXT 索引的列完全一致；中文内容需要该索引使用 ngram parser。
fn mysql(table: &str, fields: &[String], text: &str) -> (Expr, Option<Expr>) {
    let placeholders = vec!["?"; fields.len()].join(", ");
    let mut parts: Vec<Expr> = fields.iter().map(|field| column(table, field)).collect();
    parts.push(Expr::val(text.to_owned()));
    let matched = Expr::cust_with_exprs(
        format!("MATCH ({placeholders}) AGAINST (? IN NATURAL LANGUAGE MODE)"),
        parts,
    );
    (matched.clone(), Some(matched))
}

/// 每个空白分隔的词至少出现在一个可搜索列中；没有分词与相关度。
/// 两侧都转小写：TiDB 默认 `utf8mb4_bin` 下 LIKE 区分大小写，SQLite 不区分。
fn like(table: &str, fields: &[String], text: &str) -> Expr {
    let condition = text
        .split_whitespace()
        .fold(Condition::all(), |condition, term| {
            let pattern = format!("%{}%", escape_like(&term.to_lowercase()));
            let any = fields.iter().fold(Condition::any(), |any, field| {
                let lowered = Expr::from(Func::lower(column(table, field)));
                any.add(lowered.like(LikeExpr::new(pattern.clone()).escape(LIKE_ESCAPE)))
            });
            condition.add(any)
        });
    condition.into()
}

fn escape_like(term: &str) -> String {
    let mut escaped = String::with_capacity(term.len());
    for character in term.chars() {
        if matches!(character, '%' | '_' | LIKE_ESCAPE) {
            escaped.push(LIKE_ESCAPE);
        }
        escaped.push(character);
    }
    escaped
}
