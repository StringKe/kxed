use super::literal::{ident, is_plain_ident, match_terms, string, value};
use super::TextMatch;
use crate::search::{Filter, IndexSchema, SearchError, SearchRequest, SortOrder};
use std::ops::Bound;

pub(crate) const KEY_ALIAS: &str = "kxed_search_key";
pub(crate) const TOTAL_ALIAS: &str = "kxed_search_total";
const MATCH_OPTIONS: &str = "operator=AND;lenient=true";

pub(crate) struct Statements {
    pub(crate) page: String,
    pub(crate) count: String,
}

pub(crate) fn from(database: Option<&str>, table: &str) -> Result<String, SearchError> {
    Ok(match database {
        Some(database) => format!("{}.{}", ident(database)?, ident(table)?),
        None => ident(table)?,
    })
}

/// 列名来自 schema 白名单，值经字面量转义；有倒排索引时按 `SCORE()` 降序，调用方给出的排序优先，最后按 key 升序保证分页稳定。
pub(crate) fn search(
    from: &str,
    text_match: TextMatch,
    schema: &IndexSchema,
    request: &SearchRequest,
) -> Result<Statements, SearchError> {
    let mut conditions = filter_conditions(request.all_filters())?;
    if let Some(deleted_at) = schema.soft_delete_column() {
        conditions.push(format!("{} IS NULL", ident(deleted_at)?));
    }
    let text = request.query_text();
    let mut relevance = false;
    if !text.is_empty() {
        let fields = schema.searchable_fields();
        if fields.is_empty() {
            return Err(SearchError::invalid(format!(
                "index {} declares no searchable fields",
                schema.index()
            )));
        }
        let terms = match_terms(text);
        let condition = if terms.is_empty() {
            "FALSE".to_owned()
        } else {
            match text_match {
                TextMatch::InvertedIndex => {
                    relevance = true;
                    inverted(fields, &terms)?
                }
                TextMatch::Substring => substring(fields, &terms)?,
            }
        };
        conditions.push(condition);
    }
    let predicate = where_clause(&conditions);
    let key = ident(schema.key())?;
    let mut order = Vec::new();
    for sort in request.sorts() {
        order.push(format!("{} {}", ident(&sort.field)?, direction(sort.order)));
    }
    if relevance {
        order.push("SCORE() DESC".to_owned());
    }
    order.push(format!("{key} ASC"));
    let score = if relevance { ", SCORE()" } else { "" };
    let page = format!(
        "SELECT CAST({key} AS STRING) AS \"{KEY_ALIAS}\"{score} FROM {from}{predicate} ORDER BY {} LIMIT {} OFFSET {}",
        order.join(", "),
        request.limit(),
        request.offset()
    );
    let count = format!("SELECT COUNT(*) AS \"{TOTAL_ALIAS}\" FROM {from}{predicate}");
    Ok(Statements { page, count })
}

/// MATCH 的列清单是字符串参数，由服务端解析，所以列名必须是普通标识符。
fn inverted(fields: &[String], terms: &[String]) -> Result<String, SearchError> {
    if let Some(field) = fields.iter().find(|field| !is_plain_ident(field)) {
        return Err(SearchError::invalid(format!(
            "searchable field {field} must match [A-Za-z_][A-Za-z0-9_]*"
        )));
    }
    Ok(format!(
        "MATCH({}, {}, {})",
        string(&fields.join(", "))?,
        string(&terms.join(" "))?,
        string(MATCH_OPTIONS)?
    ))
}

/// 没有倒排索引时每个词至少出现在一个可搜索列中，两侧都转小写；用 POSITION 避开 LIKE 通配符。
fn substring(fields: &[String], terms: &[String]) -> Result<String, SearchError> {
    let mut all = Vec::with_capacity(terms.len());
    for term in terms {
        let needle = string(&term.to_lowercase())?;
        let mut any = Vec::with_capacity(fields.len());
        for field in fields {
            any.push(format!(
                "POSITION({needle} IN LOWER({})) > 0",
                ident(field)?
            ));
        }
        all.push(format!("({})", any.join(" OR ")));
    }
    Ok(all.join(" AND "))
}

pub(crate) fn filter_conditions<'a>(
    filters: impl IntoIterator<Item = &'a Filter>,
) -> Result<Vec<String>, SearchError> {
    let mut conditions = Vec::new();
    for filter in filters {
        match filter {
            Filter::Eq(field, operand) => {
                conditions.push(format!("{} = {}", ident(field)?, value(operand)?));
            }
            Filter::In(field, values) => {
                let values = values.iter().map(value).collect::<Result<Vec<_>, _>>()?;
                conditions.push(format!("{} IN ({})", ident(field)?, values.join(", ")));
            }
            Filter::Range {
                field,
                lower,
                upper,
            } => {
                let column = ident(field)?;
                for (bound, inclusive, exclusive) in [(lower, ">=", ">"), (upper, "<=", "<")] {
                    match bound {
                        Bound::Included(operand) => {
                            conditions.push(format!("{column} {inclusive} {}", value(operand)?));
                        }
                        Bound::Excluded(operand) => {
                            conditions.push(format!("{column} {exclusive} {}", value(operand)?));
                        }
                        Bound::Unbounded => {}
                    }
                }
            }
        }
    }
    Ok(conditions)
}

pub(crate) fn where_clause(conditions: &[String]) -> String {
    if conditions.is_empty() {
        String::new()
    } else {
        let wrapped: Vec<String> = conditions.iter().map(|c| format!("({c})")).collect();
        format!(" WHERE {}", wrapped.join(" AND "))
    }
}

pub(crate) fn direction(order: SortOrder) -> &'static str {
    match order {
        SortOrder::Asc => "ASC",
        SortOrder::Desc => "DESC",
    }
}
