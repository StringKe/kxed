use crate::search::{Filter, FilterValue, SearchError, Sort, SortOrder};
use std::ops::Bound;

/// 把 scope 过滤与业务过滤合并成一个 Typesense `filter_by` 表达式；两者都为空时返回 `None`。
pub(super) fn expression<'a>(
    filters: impl Iterator<Item = &'a Filter>,
) -> Result<Option<String>, SearchError> {
    let clauses = filters.map(clause).collect::<Result<Vec<_>, _>>()?;
    Ok(if clauses.is_empty() {
        None
    } else {
        Some(clauses.join(" && "))
    })
}

fn clause(filter: &Filter) -> Result<String, SearchError> {
    Ok(match filter {
        Filter::Eq(field, value) => format!("{field}:={}", literal(value)?),
        Filter::In(field, values) => {
            let items = values.iter().map(literal).collect::<Result<Vec<_>, _>>()?;
            format!("{field}:=[{}]", items.join(","))
        }
        Filter::Range {
            field,
            lower,
            upper,
        } => range_clause(field, lower, upper)?,
    })
}

fn range_clause(
    field: &str,
    lower: &Bound<FilterValue>,
    upper: &Bound<FilterValue>,
) -> Result<String, SearchError> {
    let mut parts = Vec::with_capacity(2);
    match lower {
        Bound::Included(value) => parts.push(format!("{field}:>={}", literal(value)?)),
        Bound::Excluded(value) => parts.push(format!("{field}:>{}", literal(value)?)),
        Bound::Unbounded => {}
    }
    match upper {
        Bound::Included(value) => parts.push(format!("{field}:<={}", literal(value)?)),
        Bound::Excluded(value) => parts.push(format!("{field}:<{}", literal(value)?)),
        Bound::Unbounded => {}
    }
    Ok(if parts.is_empty() {
        format!("{field}:!=null")
    } else {
        parts.join(" && ")
    })
}

pub(super) fn literal(value: &FilterValue) -> Result<String, SearchError> {
    Ok(match value {
        FilterValue::Bool(value) => value.to_string(),
        FilterValue::Int(value) => value.to_string(),
        FilterValue::Float(value) => value.to_string(),
        FilterValue::Text(text) => quote(text)?,
    })
}

/// 字符串值一律包进反引号，`*`、`!`、`=`、`<`、`>` 这类字符因此只是字面值，不会读成前缀匹配或运算符；反引号本身没有官方转义方式，出现反引号的值一律拒绝。
pub(crate) fn quote(text: &str) -> Result<String, SearchError> {
    if text.contains('`') {
        return Err(SearchError::invalid(
            "filter values must not contain a backtick",
        ));
    }
    Ok(format!("`{text}`"))
}

pub(super) fn sort_by(sorts: &[Sort]) -> Option<String> {
    if sorts.is_empty() {
        return None;
    }
    let terms: Vec<String> = sorts
        .iter()
        .map(|sort| {
            let direction = match sort.order {
                SortOrder::Asc => "asc",
                SortOrder::Desc => "desc",
            };
            format!("{}:{direction}", sort.field)
        })
        .collect();
    Some(terms.join(","))
}

#[cfg(test)]
mod tests {
    use super::{expression, quote};
    use crate::search::{Filter, FilterValue};

    #[test]
    fn every_text_value_is_quoted_so_operators_stay_literal() {
        assert_eq!(quote("Jo*").unwrap(), "`Jo*`");
        assert_eq!(quote("plain").unwrap(), "`plain`");
        assert_eq!(quote("").unwrap(), "``");
        assert_eq!(quote("a && b:=[c]").unwrap(), "`a && b:=[c]`");
        assert!(quote("a`b").is_err());
        let filters = [
            Filter::eq("name", "!=x"),
            Filter::eq("age", FilterValue::Int(3)),
        ];
        assert_eq!(
            expression(filters.iter()).unwrap().as_deref(),
            Some("name:=`!=x` && age:=3")
        );
    }
}
