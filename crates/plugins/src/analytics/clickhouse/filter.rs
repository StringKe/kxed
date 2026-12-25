use super::client::Params;
use super::columns::{DELETED, ident, timestamp};
use crate::search::{FieldType, Filter, FilterValue, IndexSchema, SearchError};
use std::ops::Bound;

const TIMESTAMP_PARAM: &str = "DateTime64(3, 'UTC')";

/// `FINAL` 之后的行级条件：排除墓碑，再按 AND 叠加 scope 与业务过滤。
/// 这些条件必须在去重之后求值，查询因此关闭 `optimize_move_to_prewhere_if_final`。
pub(super) fn conditions<'a>(
    schema: &IndexSchema,
    filters: impl IntoIterator<Item = &'a Filter>,
    params: &mut Params,
) -> Result<Vec<String>, SearchError> {
    let mut conditions = vec![format!("`{DELETED}` = 0")];
    for filter in filters {
        let column = ident(filter.field())?;
        let kind = schema.field_type(filter.field());
        match filter {
            Filter::Eq(_, value) => {
                conditions.push(format!("{column} = {}", bind(kind, value, params)?));
            }
            Filter::In(_, values) => {
                let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
                for value in values {
                    let (ty, text) = literal(kind, value)?;
                    match groups.iter_mut().find(|(seen, _)| *seen == ty) {
                        Some((_, texts)) => texts.push(text),
                        None => groups.push((ty, vec![text])),
                    }
                }
                let any: Vec<String> = groups
                    .iter()
                    .flat_map(|(ty, texts)| params.arrays(ty, texts))
                    .map(|placeholder| format!("{column} IN {placeholder}"))
                    .collect();
                conditions.push(format!("({})", any.join(" OR ")));
            }
            Filter::Range { lower, upper, .. } => {
                for (bound, inclusive, exclusive) in [(lower, ">=", ">"), (upper, "<=", "<")] {
                    let (operator, value) = match bound {
                        Bound::Included(value) => (inclusive, value),
                        Bound::Excluded(value) => (exclusive, value),
                        Bound::Unbounded => continue,
                    };
                    let placeholder = bind(kind, value, params)?;
                    conditions.push(format!("{column} {operator} {placeholder}"));
                }
            }
        }
    }
    Ok(conditions)
}

fn bind(
    kind: Option<FieldType>,
    value: &FilterValue,
    params: &mut Params,
) -> Result<String, SearchError> {
    let (ty, text) = literal(kind, value)?;
    Ok(params.bind(ty, &text))
}

/// 时间列上的文本值先换算成 UTC 的 DateTime64，其余按值的类型绑定。
fn literal(
    kind: Option<FieldType>,
    value: &FilterValue,
) -> Result<(&'static str, String), SearchError> {
    Ok(match (kind, value) {
        (Some(FieldType::Timestamp), FilterValue::Text(text)) => {
            let at = timestamp(text).ok_or_else(|| {
                SearchError::invalid("a timestamp filter value must be RFC 3339 text")
            })?;
            (TIMESTAMP_PARAM, at)
        }
        (_, FilterValue::Bool(flag)) => ("Bool", flag.to_string()),
        (_, FilterValue::Int(number)) => ("Int64", number.to_string()),
        (_, FilterValue::Float(number)) if number.is_finite() => ("Float64", number.to_string()),
        (_, FilterValue::Float(_)) => {
            return Err(SearchError::invalid("a float filter value must be finite"));
        }
        (_, FilterValue::Text(text)) => ("String", text.clone()),
    })
}

/// 每个空白分隔的词至少出现在一个可搜索列中，不区分大小写；没有分词与相关度。
pub(super) fn text_condition(
    schema: &IndexSchema,
    text: &str,
    params: &mut Params,
) -> Result<Option<String>, SearchError> {
    if text.is_empty() {
        return Ok(None);
    }
    let fields = schema.searchable_fields();
    if fields.is_empty() {
        return Err(SearchError::invalid(format!(
            "index {} declares no searchable fields",
            schema.index()
        )));
    }
    let lowered = fields
        .iter()
        .map(|field| {
            let column = ident(field)?;
            Ok(match schema.field_type(field) {
                None | Some(FieldType::Text) => format!("lowerUTF8({column})"),
                Some(_) => format!("lowerUTF8(toString({column}))"),
            })
        })
        .collect::<Result<Vec<_>, SearchError>>()?;
    let terms = text
        .split_whitespace()
        .map(|term| {
            let pattern = params.bind(
                "String",
                &format!("%{}%", escape_like(&term.to_lowercase())),
            );
            let any: Vec<String> = lowered
                .iter()
                .map(|column| format!("{column} LIKE {pattern}"))
                .collect();
            format!("({})", any.join(" OR "))
        })
        .collect::<Vec<_>>();
    Ok(Some(terms.join(" AND ")))
}

fn escape_like(term: &str) -> String {
    let mut escaped = String::with_capacity(term.len());
    for character in term.chars() {
        if matches!(character, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}
