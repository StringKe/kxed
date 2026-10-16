//! 视图偏好与树形维度。列顺序与密度只改渲染，不参与重新取数的判定；树形父字段是服务端声明，
//! 不进 URL，数据源据此只对根行分页。

use super::TableQuery;

/// 行高密度，对应 Ant Table 的 `size`：default 55、middle 47、small 39 三档，缺省 middle，
/// 与 Ant 后台列表的常用档一致。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TableDensity {
    Default,
    #[default]
    Middle,
    Small,
}

impl TableDensity {
    pub const ALL: [Self; 3] = [Self::Default, Self::Middle, Self::Small];

    /// URL、wire 与 `data-density` 上的写法。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Middle => "middle",
            Self::Small => "small",
        }
    }

    /// 无法识别的取值返回 None，调用方保留原状态。
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "default" | "large" => Some(Self::Default),
            "middle" | "medium" => Some(Self::Middle),
            "small" | "compact" => Some(Self::Small),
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

    /// 树形表格里指向父记录的字段。数据源收到它时只返回根行并按根行分页，子行经
    /// `RecordSource::children` 按父 key 取回。
    pub fn tree_parent(&self) -> Option<&str> {
        self.tree_parent.as_deref()
    }

    pub fn with_tree(mut self, parent_field: impl Into<String>) -> Self {
        self.tree_parent = Some(parent_field.into());
        self.reset_pagination();
        self
    }
}
