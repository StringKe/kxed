use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// 一页最多条数的缺省上限；列表规格可以再收紧。
pub const MAX_PER_PAGE: u32 = 100;
/// 搜索词的字符上限，按字符而不是字节计。
pub const MAX_SEARCH_CHARS: usize = 256;

/// 列表查询的排序方向。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    #[default]
    Asc,
    Desc,
}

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

/// 列表类 procedure 唯一的输入类型。列名与筛选键是否允许由服务端的列表规格判定，这里只检查长度上限。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ListInput {
    pub search: Option<String>,
    pub col_search: BTreeMap<String, String>,
    pub sort: Vec<SortKey>,
    pub group: Option<String>,
    pub filters: BTreeMap<String, FilterValue>,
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
        if self
            .per_page
            .is_some_and(|per_page| per_page > MAX_PER_PAGE)
        {
            let message = format!("greater than {MAX_PER_PAGE}");
            report.append(parent().join("per_page"), garde::Error::new(message));
        }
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
