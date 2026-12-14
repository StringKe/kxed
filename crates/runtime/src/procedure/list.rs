use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use utoipa::ToSchema;

/// 一页最多条数的缺省上限；列表规格可以再收紧。
pub const MAX_PER_PAGE: u32 = 100;
/// 搜索词的字符上限，按字符而不是字节计。
pub const MAX_SEARCH_CHARS: usize = 256;
/// 一次列表查询允许携带的最大排序列数，防止客户端构造过长 `ORDER BY`。
pub const MAX_SORT_KEYS: usize = 16;
/// 单次列表查询允许携带的结构化高级筛选规则上限。
pub const MAX_FILTER_RULES: usize = 16;
/// `in` / `not_in` 操作符允许携带的候选值上限。
pub const MAX_FILTER_IN_VALUES: usize = 100;

/// 列表查询的排序方向与高级筛选契约，统一复用 `kxed_core`。
pub use kxed_core::{FilterMatch, FilterOp, SortDirection};

/// 单个列表排序键：列名与排序方向。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SortKey {
    pub column: String,
    #[serde(default)]
    pub direction: SortDirection,
}

/// 筛选值：字符串、数字、布尔或字符串数组。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum FilterValue {
    Bool(bool),
    Number(f64),
    Text(String),
    Many(Vec<String>),
}

/// 单条结构化高级筛选规则：列名、操作符与至多两个操作数。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FilterRule {
    pub field: String,
    pub op: FilterOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<FilterValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_to: Option<FilterValue>,
}

/// 列表类 procedure 唯一的输入类型。列名与筛选键是否允许由服务端的列表规格判定，这里只检查长度上限。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ListInput {
    pub search: Option<String>,
    pub col_search: BTreeMap<String, String>,
    pub sort: Vec<SortKey>,
    pub group: Option<String>,
    pub filters: BTreeMap<String, FilterValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filter_rules: Vec<FilterRule>,
    #[serde(default, skip_serializing_if = "FilterMatch::is_all")]
    pub filter_match: FilterMatch,
    pub parent: Option<String>,
    pub trashed: bool,
    pub page: Option<u32>,
    pub after: Option<String>,
    pub per_page: Option<u32>,
}

impl ListInput {
    /// 未给出时取 `max`，给出时不得超过 `max`，0 按 1 计。
    pub fn per_page_within(&self, max: u32) -> u32 {
        self.per_page.unwrap_or(max).clamp(1, max)
    }

    pub fn page_number(&self) -> u32 {
        self.page.unwrap_or(1).max(1)
    }
}

impl garde::Validate for ListInput {
    type Context = ();

    fn validate_into(
        &self,
        _: &Self::Context,
        parent: &mut dyn FnMut() -> garde::Path,
        report: &mut garde::Report,
    ) {
        let too_long = |text: &str| text.chars().count() > MAX_SEARCH_CHARS;
        if self.search.as_deref().is_some_and(too_long) {
            report.append(parent().join("search"), length_error());
        }
        for (column, text) in &self.col_search {
            if too_long(text) {
                report.append(
                    parent().join("col_search").join(column.as_str()),
                    length_error(),
                );
            }
        }
        if self.sort.len() > MAX_SORT_KEYS {
            let message = format!("more than {MAX_SORT_KEYS} sort keys");
            report.append(parent().join("sort"), garde::Error::new(message));
        }
        let mut seen_sort = BTreeSet::new();
        for (index, key) in self.sort.iter().enumerate() {
            let trimmed = key.column.trim();
            if trimmed.is_empty() {
                report.append(
                    parent().join("sort").join(index).join("column"),
                    garde::Error::new("must not be empty"),
                );
            } else if !seen_sort.insert(trimmed) {
                report.append(
                    parent().join("sort").join(index).join("column"),
                    garde::Error::new("duplicate sort column"),
                );
            }
        }
        if self
            .per_page
            .is_some_and(|per_page| per_page > MAX_PER_PAGE)
        {
            let message = format!("greater than {MAX_PER_PAGE}");
            report.append(parent().join("per_page"), garde::Error::new(message));
        }
        if self.filter_rules.len() > MAX_FILTER_RULES {
            let message = format!("more than {MAX_FILTER_RULES} filter rules");
            report.append(parent().join("filter_rules"), garde::Error::new(message));
        }
        for (index, rule) in self.filter_rules.iter().enumerate() {
            validate_filter_rule(rule, index, parent, report);
        }
    }
}

fn validate_filter_rule(
    rule: &FilterRule,
    index: usize,
    parent: &mut dyn FnMut() -> garde::Path,
    report: &mut garde::Report,
) {
    let mut rule_path = || parent().join("filter_rules").join(index);
    if rule.field.trim().is_empty() {
        report.append(
            rule_path().join("field"),
            garde::Error::new("field cannot be empty"),
        );
    } else if rule.field.chars().count() > MAX_SEARCH_CHARS {
        report.append(rule_path().join("field"), length_error());
    }
    if let Some(value) = &rule.value {
        validate_filter_value(value, &mut rule_path, "value", report);
    }
    if let Some(value_to) = &rule.value_to {
        validate_filter_value(value_to, &mut rule_path, "value_to", report);
    }
    if rule.op == FilterOp::Between && rule.value.is_none() && rule.value_to.is_none() {
        report.append(
            rule_path().join("value"),
            garde::Error::new("between requires at least one bound"),
        );
    }
    if !rule.op.requires_value() {
        if rule.value.is_some() {
            report.append(
                rule_path().join("value"),
                garde::Error::new("null operator does not accept a value"),
            );
        }
        if rule.value_to.is_some() {
            report.append(
                rule_path().join("value_to"),
                garde::Error::new("null operator does not accept a value"),
            );
        }
    }
}

fn validate_filter_value(
    value: &FilterValue,
    rule_path: &mut dyn FnMut() -> garde::Path,
    field: &'static str,
    report: &mut garde::Report,
) {
    let too_long = |text: &str| text.chars().count() > MAX_SEARCH_CHARS;
    match value {
        FilterValue::Text(text) if too_long(text) => {
            report.append(rule_path().join(field), length_error())
        }
        FilterValue::Many(items) => {
            if items.len() > MAX_FILTER_IN_VALUES {
                let message = format!("more than {MAX_FILTER_IN_VALUES} values");
                report.append(rule_path().join(field), garde::Error::new(message));
            }
            if items.iter().any(|item| too_long(item)) {
                report.append(rule_path().join(field), length_error());
            }
        }
        _ => {}
    }
}

/// 远程选项 query 的输入：搜索词、从 1 起算的页码与当前选中值，query 一并返回已选值的标签。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct OptionsInput {
    pub search: String,
    pub page: u32,
    pub values: Vec<String>,
}

impl OptionsInput {
    pub fn page_number(&self) -> u32 {
        self.page.max(1)
    }
}

impl garde::Validate for OptionsInput {
    type Context = ();

    fn validate_into(
        &self,
        _: &Self::Context,
        parent: &mut dyn FnMut() -> garde::Path,
        report: &mut garde::Report,
    ) {
        if self.search.chars().count() > MAX_SEARCH_CHARS {
            report.append(parent().join("search"), length_error());
        }
        if self.values.len() > MAX_PER_PAGE as usize {
            let message = format!("more than {MAX_PER_PAGE} values");
            report.append(parent().join("values"), garde::Error::new(message));
        }
    }
}

fn length_error() -> garde::Error {
    garde::Error::new(format!("length is greater than {MAX_SEARCH_CHARS}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_validation_rejects_blank_duplicate_and_excess_keys() {
        let valid = ListInput {
            sort: vec![
                SortKey {
                    column: "created_at".to_owned(),
                    direction: SortDirection::Desc,
                },
                SortKey {
                    column: "id".to_owned(),
                    direction: SortDirection::Desc,
                },
            ],
            ..Default::default()
        };
        assert!(garde::Validate::validate(&valid).is_ok());

        let invalid = ListInput {
            sort: vec![
                SortKey {
                    column: "  ".to_owned(),
                    direction: SortDirection::Asc,
                },
                SortKey {
                    column: "created_at".to_owned(),
                    direction: SortDirection::Desc,
                },
                SortKey {
                    column: "created_at".to_owned(),
                    direction: SortDirection::Asc,
                },
            ],
            ..Default::default()
        };
        let err = garde::Validate::validate(&invalid).unwrap_err();
        let paths: Vec<String> = err.iter().map(|(p, _)| p.to_string()).collect();
        assert_eq!(paths, ["sort[0].column", "sort[2].column"]);

        let too_many = ListInput {
            sort: (0..=MAX_SORT_KEYS)
                .map(|i| SortKey {
                    column: format!("col_{i}"),
                    direction: SortDirection::Asc,
                })
                .collect(),
            ..Default::default()
        };
        let err = garde::Validate::validate(&too_many).unwrap_err();
        assert!(err.iter().any(|(p, _)| p.to_string() == "sort"));
    }
}
