//! 视图偏好与树形维度。列顺序与密度只改渲染，不参与重新取数的判定；树形父字段是服务端声明，不进 URL，数据源据此只对根行分页。

use super::TableQuery;
use crate::sdui::table::column::ColumnFixed;
use std::collections::BTreeMap;

/// 行高密度：large 55、middle 47、small 39 三档，缺省 middle。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TableDensity {
    Large,
    #[default]
    Middle,
    Small,
}

impl TableDensity {
    pub const ALL: [Self; 3] = [Self::Large, Self::Middle, Self::Small];

    /// URL、wire 与 `data-density` 上的写法。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Large => "large",
            Self::Middle => "middle",
            Self::Small => "small",
        }
    }

    /// 只认 `as_str` 的三个取值；无法识别的返回 None，调用方保留原状态。
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "large" => Some(Self::Large),
            "middle" => Some(Self::Middle),
            "small" => Some(Self::Small),
            _ => None,
        }
    }
}

impl TableQuery {
    /// 用户排过的列顺序。None 表示按表格声明顺序渲染；未列出的列按声明顺序补在末尾。
    pub fn column_order(&self) -> Option<&[String]> {
        self.column_order.as_deref()
    }

    /// 列顺序不改变结果集，写入它不复位页码。重复项只保留第一次出现。
    pub fn set_column_order(&mut self, order: Option<Vec<String>>) {
        self.column_order = order.map(|columns| {
            let mut seen = std::collections::BTreeSet::new();
            columns
                .into_iter()
                .filter(|column| !column.is_empty() && seen.insert(column.clone()))
                .collect()
        });
    }

    pub fn with_column_order(mut self, order: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.set_column_order(Some(order.into_iter().map(Into::into).collect()));
        self
    }

    /// 运行时列固定覆盖：`Some(ColumnFixed::Start/End)` 固定到对应侧，`None` 表示显式取消固定。
    pub const fn pinned_columns(&self) -> &BTreeMap<String, Option<ColumnFixed>> {
        &self.pinned_columns
    }

    /// 某列的运行时固定覆盖；返回 `None` 表示沿用列声明的默认 `fixed`。
    pub fn pinned_column(&self, column: &str) -> Option<Option<ColumnFixed>> {
        self.pinned_columns.get(column).copied()
    }

    /// 切换某一列的运行时固定状态；不改变结果集，不复位页码。
    pub fn set_pinned_column(&mut self, column: impl Into<String>, side: Option<ColumnFixed>) {
        let column = column.into();
        if !column.is_empty() {
            self.pinned_columns.insert(column, side);
        }
    }

    pub fn set_pinned_columns(&mut self, pins: BTreeMap<String, Option<ColumnFixed>>) {
        self.pinned_columns = pins
            .into_iter()
            .filter(|(column, _)| !column.is_empty())
            .collect();
    }

    pub fn clear_pinned_columns(&mut self) {
        self.pinned_columns.clear();
    }

    pub fn with_pinned_column(
        mut self,
        column: impl Into<String>,
        side: Option<ColumnFixed>,
    ) -> Self {
        self.set_pinned_column(column, side);
        self
    }

    /// 用户选过的密度。None 表示沿用 `Table::density` 的默认值。
    pub const fn density(&self) -> Option<TableDensity> {
        self.density
    }

    pub fn set_density(&mut self, density: Option<TableDensity>) {
        self.density = density;
    }

    pub fn with_density(mut self, density: TableDensity) -> Self {
        self.density = Some(density);
        self
    }

    /// 树形表格里指向父记录的字段。数据源收到它时只返回根行并按根行分页，子行经 `RecordSource::children` 按父 key 取回。
    pub fn tree_parent(&self) -> Option<&str> {
        self.tree_parent.as_deref()
    }

    pub fn with_tree(mut self, parent_field: impl Into<String>) -> Self {
        self.tree_parent = Some(parent_field.into());
        self.reset_pagination();
        self
    }
}
