//! 排序与分组维度。两者都只声明「按哪一列、朝哪个方向」，真正的排序由 `RecordSource` 执行，组内记录顺序仍归排序维度管。

pub use kxed_core::SortDirection;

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

    /// 显式关闭默认排序注入（清空当前排序并标记禁止由 PanelDefaults 自动补入默认排序）。
    pub fn without_default_sort(mut self) -> Self {
        self.default_sort_disabled = true;
        if !self.sorts.is_empty() {
            self.sorts.clear();
            self.reset_pagination();
        }
        self
    }

    /// 是否显式禁用了全局/默认排序注入。
    pub const fn is_default_sort_disabled(&self) -> bool {
        self.default_sort_disabled
    }

    /// 点一次列头之后的单列排序：升序 -> 降序 -> 清除，三态循环。
    pub fn next_sort(&self, column: &str) -> Option<TableSort> {
        let column = column.trim();
        if column.is_empty() {
            return None;
        }
        match self.sorts.as_slice() {
            [current] if current.column() == column => match current.direction() {
                SortDirection::Ascending => Some(TableSort::descending(column)),
                SortDirection::Descending => None,
            },
            _ => Some(TableSort::ascending(column)),
        }
    }

    /// 感知默认排序的单列点击目标：无默认排序保持原三态；有单列默认排序时点击默认列在默认方向与反方向间翻转，清除其他列回到默认排序。
    pub fn next_sorts_with_defaults(&self, column: &str, defaults: &Self) -> Vec<TableSort> {
        let column = column.trim();
        if column.is_empty() {
            return self.sorts.clone();
        }
        match defaults.sorts() {
            [] => self.next_sort(column).into_iter().collect(),
            [default_sort] => {
                if column == default_sort.column() {
                    match self.sorts.as_slice() {
                        [current] if current == default_sort => {
                            vec![TableSort::new(column, default_sort.direction().reversed())]
                        }
                        _ => vec![default_sort.clone()],
                    }
                } else {
                    match self.sorts.as_slice() {
                        [current] if current.column() == column => match current.direction() {
                            SortDirection::Ascending => vec![TableSort::descending(column)],
                            SortDirection::Descending => vec![default_sort.clone()],
                        },
                        _ => vec![TableSort::ascending(column)],
                    }
                }
            }
            many => match self.sorts.as_slice() {
                [current] if current.column() == column => match current.direction() {
                    SortDirection::Ascending => vec![TableSort::descending(column)],
                    SortDirection::Descending => many.to_vec(),
                },
                _ => vec![TableSort::ascending(column)],
            },
        }
    }

    /// 感知默认排序的组合排序切换目标（Shift+点击）：当前恰好是单列默认排序时先翻转方向，移除最后一列时回落默认排序。
    pub fn next_multi_sorts_with_defaults(&self, column: &str, defaults: &Self) -> Vec<TableSort> {
        let column = column.trim();
        if column.is_empty() {
            return self.sorts.clone();
        }
        let mut next = self.sorts.clone();
        if defaults.sorts().len() == 1 && next.as_slice() == defaults.sorts() {
            let default_sort = &defaults.sorts()[0];
            if column == default_sort.column() {
                next[0] = TableSort::new(column, default_sort.direction().reversed());
                return next;
            }
        }
        if let Some(index) = next.iter().position(|sort| sort.column() == column) {
            match next[index].direction() {
                SortDirection::Ascending => {
                    next[index] = TableSort::descending(column);
                }
                SortDirection::Descending => {
                    next.remove(index);
                }
            }
        } else {
            next.push(TableSort::ascending(column));
        }
        if next.is_empty() && !defaults.sorts().is_empty() {
            return defaults.sorts().to_vec();
        }
        next
    }

    pub fn set_sort(&mut self, sort: Option<TableSort>) {
        let next: Vec<TableSort> = sort
            .into_iter()
            .filter(|sort| !sort.column().trim().is_empty())
            .collect();
        self.apply_sorts_checked(next);
    }

    /// 写入多列排序键：去重并过滤空列名，按传入顺序保留优先级；仅在排序实际变更时复位分页。
    pub fn set_sorts(&mut self, sorts: Vec<TableSort>) {
        let mut seen = std::collections::BTreeSet::new();
        let next: Vec<TableSort> = sorts
            .into_iter()
            .filter(|sort| {
                let column = sort.column().trim();
                !column.is_empty() && seen.insert(column.to_string())
            })
            .collect();
        self.apply_sorts_checked(next);
    }

    pub fn toggle_sort(&mut self, column: &str) {
        let next = self.next_sort(column);
        self.set_sort(next);
    }

    /// 按默认排序规则执行单列切换，并保持 `default_sort_disabled` 与 `defaults` 对齐以闭合 URL 比较。
    pub fn toggle_sort_with_defaults(&mut self, column: &str, defaults: &Self) {
        let next = self.next_sorts_with_defaults(column, defaults);
        self.set_sorts(next);
        self.sync_default_sort_disabled(defaults);
    }

    /// 组合排序切换（Shift+点击）：在保留其他排序列的前提下，对该列执行 升序 -> 降序 -> 移除 三态循环。
    pub fn toggle_multi_sort(&mut self, column: &str) {
        let column = column.trim();
        if column.is_empty() {
            return;
        }
        let mut next = self.sorts.clone();
        if let Some(index) = next.iter().position(|sort| sort.column() == column) {
            match next[index].direction() {
                SortDirection::Ascending => {
                    next[index] = TableSort::descending(column);
                }
                SortDirection::Descending => {
                    next.remove(index);
                }
            }
        } else {
            next.push(TableSort::ascending(column));
        }
        self.apply_sorts_checked(next);
    }

    /// 感知默认排序的组合排序切换（Shift+点击）。
    pub fn toggle_multi_sort_with_defaults(&mut self, column: &str, defaults: &Self) {
        let next = self.next_multi_sorts_with_defaults(column, defaults);
        self.set_sorts(next);
        self.sync_default_sort_disabled(defaults);
    }

    pub(crate) fn sync_default_sort_disabled(&mut self, defaults: &Self) {
        if self.sorts.is_empty() && defaults.default_sort_disabled {
            self.default_sort_disabled = true;
        }
    }

    fn apply_sorts_checked(&mut self, next: Vec<TableSort>) {
        if !next.is_empty() {
            self.default_sort_disabled = false;
        }
        if self.sorts != next {
            self.sorts = next;
            self.reset_pagination();
        }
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
