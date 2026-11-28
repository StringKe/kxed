//! 点进列表页时内容区占位的形状：勾选框、缩略图与筛选卡按这张表真实有的部分出，占位到内容之间不跳变。

use super::Table;
use crate::sdui::RouteSkeleton;

impl Table {
    /// 与这张表同形的列表占位：有筛选器是筛选卡加表格，只有搜索框是搜索条加表格；有勾选框与图片列时占位也有。
    /// 只有搜索框的占位不带勾选框与缩略图。
    pub fn route_skeleton(&self) -> RouteSkeleton {
        let thumbnail = self.columns.iter().any(|column| column.shows_thumbnail());
        match (
            self.toolbar.filters.is_empty(),
            self.rows.selectable,
            thumbnail,
        ) {
            (true, ..) => RouteSkeleton::ListSearch,
            (false, false, false) => RouteSkeleton::List,
            (false, true, false) => RouteSkeleton::ListSelectable,
            (false, false, true) => RouteSkeleton::ListMedia,
            (false, true, true) => RouteSkeleton::ListMediaSelectable,
        }
    }
}
