//! 排序与分组维度。两者都只声明「按哪一列、朝哪个方向」，真正的排序由 `RecordSource` 执行，
//! 组内记录顺序仍归排序维度管。

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    /// URL 与 wire 上的写法。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ascending => "asc",
            Self::Descending => "desc",
        }
    }

    /// `aria-sort` 的取值，列头直接用它标注当前排序。
    pub const fn aria_sort(self) -> &'static str {
        match self {
            Self::Ascending => "ascending",
            Self::Descending => "descending",
        }
    }

    pub const fn reversed(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }

    /// 无法识别的方向返回 None，调用方保留原状态而不是猜一个。
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "asc" | "ascending" => Some(Self::Ascending),
            "desc" | "descending" => Some(Self::Descending),
            _ => None,
        }
    }
}

/// 当前排序：一列加一个方向。「没有排序」由 `Option<TableSort>` 的 None 表达。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableSort {
    column: String,
    direction: SortDirection,
}

impl TableSort {
    pub fn new(column: impl Into<String>, direction: SortDirection) -> Self {
        Self {
            column: column.into(),
            direction,
        }
    }

    pub fn ascending(column: impl Into<String>) -> Self {
        Self::new(column, SortDirection::Ascending)
    }

    pub fn descending(column: impl Into<String>) -> Self {
        Self::new(column, SortDirection::Descending)
    }

    pub fn column(&self) -> &str {
        &self.column
    }

    pub const fn direction(&self) -> SortDirection {
        self.direction
    }
}

/// 当前分组：按哪一列分组、组与组之间怎么排。`RecordSource` 负责返回已经按组排好序的记录，
/// 并在 `RecordPage` 里给出组边界；渲染层只插入组标题行与组汇总行，不自己重排。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableGroup {
    column: String,
    direction: SortDirection,
}

impl TableGroup {
    pub fn new(column: impl Into<String>, direction: SortDirection) -> Self {
        Self {
            column: column.into(),
            direction,
        }
    }

    pub fn ascending(column: impl Into<String>) -> Self {
        Self::new(column, SortDirection::Ascending)
    }

    pub fn descending(column: impl Into<String>) -> Self {
        Self::new(column, SortDirection::Descending)
    }

    pub fn column(&self) -> &str {
        &self.column
    }

    pub const fn direction(&self) -> SortDirection {
        self.direction
    }
}
