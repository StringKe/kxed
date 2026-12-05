//! 排序与分组维度。两者都只声明「按哪一列、朝哪个方向」，真正的排序由 `RecordSource` 执行，组内记录顺序仍归排序维度管。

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

/// 当前分组：按哪一列分组、组与组之间怎么排。`RecordSource` 负责返回已经按组排好序的记录，并在 `RecordPage` 里给出组边界；渲染层只插入组标题行与组汇总行，不自己重排。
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

impl super::TableQuery {
    /// 主排序列（兼容单列排序接口）。
    pub fn sort(&self) -> Option<&TableSort> {
        self.sorts.first()
    }

    /// 全部排序键，按优先级从高到低排列。
    pub fn sorts(&self) -> &[TableSort] {
        &self.sorts
    }

    /// 某一列当前的排序方向，列头据此渲染 `aria-sort` 与方向图标。
    pub fn sort_direction(&self, column: &str) -> Option<SortDirection> {
        self.sorts
            .iter()
            .find(|sort| sort.column() == column)
            .map(TableSort::direction)
    }

    /// 某一列在组合排序中的优先级序号（从 1 开始）。未参与排序时返回 `None`。
    pub fn sort_priority(&self, column: &str) -> Option<usize> {
        self.sorts
            .iter()
            .position(|sort| sort.column() == column)
            .map(|index| index + 1)
    }

    /// 点一次列头之后的单列排序：升序 -> 降序 -> 清除，三态循环。
    pub fn next_sort(&self, column: &str) -> Option<TableSort> {
        match self.sorts.as_slice() {
            [current] if current.column() == column => match current.direction() {
                SortDirection::Ascending => Some(TableSort::descending(column)),
                SortDirection::Descending => None,
            },
            _ => Some(TableSort::ascending(column)),
        }
    }

    pub fn set_sort(&mut self, sort: Option<TableSort>) {
        self.sorts = sort.into_iter().collect();
        self.reset_pagination();
    }

    /// 写入多列排序键：去重并过滤空列名，按传入顺序保留优先级。
    pub fn set_sorts(&mut self, sorts: Vec<TableSort>) {
        let mut seen = std::collections::BTreeSet::new();
        self.sorts = sorts
            .into_iter()
            .filter(|sort| !sort.column().is_empty() && seen.insert(sort.column().to_string()))
            .collect();
        self.reset_pagination();
    }

    pub fn toggle_sort(&mut self, column: &str) {
        let next = self.next_sort(column);
        self.set_sort(next);
    }

    /// 组合排序切换（Shift+点击）：在保留其他排序列的前提下，对该列执行 升序 -> 降序 -> 移除 三态循环。
    pub fn toggle_multi_sort(&mut self, column: &str) {
        if column.is_empty() {
            return;
        }
        if let Some(index) = self.sorts.iter().position(|sort| sort.column() == column) {
            match self.sorts[index].direction() {
                SortDirection::Ascending => {
                    self.sorts[index] = TableSort::descending(column);
                }
                SortDirection::Descending => {
                    self.sorts.remove(index);
                }
            }
        } else {
            self.sorts.push(TableSort::ascending(column));
        }
        self.reset_pagination();
    }

    pub fn with_sort(mut self, sort: TableSort) -> Self {
        self.set_sort(Some(sort));
        self
    }

    pub fn with_sorts(mut self, sorts: impl IntoIterator<Item = TableSort>) -> Self {
        self.set_sorts(sorts.into_iter().collect());
        self
    }
}
