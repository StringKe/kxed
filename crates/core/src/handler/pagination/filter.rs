//! 列表结构化高级筛选的操作符与逻辑组合模式。

use serde::{Deserialize, Serialize};

/// 结构化筛选条件支持的比较与匹配操作符。
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    Eq,
    Ne,
    In,
    NotIn,
    Gt,
    Gte,
    Lt,
    Lte,
    Between,
    Prefix,
    Contains,
    IsNull,
    IsNotNull,
}

impl FilterOp {
    /// 全部操作符，按声明顺序排列。
    pub const fn all() -> [Self; 13] {
        [
            Self::Eq,
            Self::Ne,
            Self::In,
            Self::NotIn,
            Self::Gt,
            Self::Gte,
            Self::Lt,
            Self::Lte,
            Self::Between,
            Self::Prefix,
            Self::Contains,
            Self::IsNull,
            Self::IsNotNull,
        ]
    }

    /// URL 与 wire 上的 snake_case 名称。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Ne => "ne",
            Self::In => "in",
            Self::NotIn => "not_in",
            Self::Gt => "gt",
            Self::Gte => "gte",
            Self::Lt => "lt",
            Self::Lte => "lte",
            Self::Between => "between",
            Self::Prefix => "prefix",
            Self::Contains => "contains",
            Self::IsNull => "is_null",
            Self::IsNotNull => "is_not_null",
        }
    }

    /// 从字符串解析操作符，忽略首尾空白与大小写。
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "eq" => Some(Self::Eq),
            "ne" => Some(Self::Ne),
            "in" => Some(Self::In),
            "not_in" => Some(Self::NotIn),
            "gt" => Some(Self::Gt),
            "gte" => Some(Self::Gte),
            "lt" => Some(Self::Lt),
            "lte" => Some(Self::Lte),
            "between" => Some(Self::Between),
            "prefix" => Some(Self::Prefix),
            "contains" => Some(Self::Contains),
            "is_null" => Some(Self::IsNull),
            "is_not_null" => Some(Self::IsNotNull),
            _ => None,
        }
    }

    /// 是否为文本模糊/模式匹配操作符。
    pub const fn is_fuzzy(self) -> bool {
        matches!(self, Self::Prefix | Self::Contains)
    }

    /// 是否通常可走 B-Tree 索引（排除前导通配与否定匹配）。
    pub const fn is_index_friendly(self) -> bool {
        matches!(
            self,
            Self::Eq
                | Self::In
                | Self::Gt
                | Self::Gte
                | Self::Lt
                | Self::Lte
                | Self::Between
                | Self::Prefix
                | Self::IsNull
        )
    }

    /// 是否需要携带筛选值（`IsNull` 与 `IsNotNull` 不带值）。
    pub const fn requires_value(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull)
    }

    /// 是否需要区间两端（仅 `Between`）。
    pub const fn requires_range(self) -> bool {
        matches!(self, Self::Between)
    }

    /// 对应内置 i18n 文案键。
    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Eq => "sdui-filter-op-eq",
            Self::Ne => "sdui-filter-op-ne",
            Self::In => "sdui-filter-op-in",
            Self::NotIn => "sdui-filter-op-not-in",
            Self::Gt => "sdui-filter-op-gt",
            Self::Gte => "sdui-filter-op-gte",
            Self::Lt => "sdui-filter-op-lt",
            Self::Lte => "sdui-filter-op-lte",
            Self::Between => "sdui-filter-op-between",
            Self::Prefix => "sdui-filter-op-prefix",
            Self::Contains => "sdui-filter-op-contains",
            Self::IsNull => "sdui-filter-op-is-null",
            Self::IsNotNull => "sdui-filter-op-is-not-null",
        }
    }
}

/// 多条筛选规则之间的逻辑组合方式。
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FilterMatch {
    #[default]
    All,
    Any,
}

impl FilterMatch {
    /// URL 与 wire 上的名称（`"all"` / `"any"`）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Any => "any",
        }
    }

    /// 从字符串解析组合方式，忽略首尾空白与大小写。
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "all" => Some(Self::All),
            "any" => Some(Self::Any),
            _ => None,
        }
    }

    /// 是否为默认的全部满足（AND）语义。
    pub const fn is_all(&self) -> bool {
        matches!(self, Self::All)
    }
}
