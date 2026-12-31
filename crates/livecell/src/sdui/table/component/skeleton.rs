//! 点进列表页时内容区占位的形状：页签条、筛选排布、列数、勾选框与缩略图按这张表真实有的部分出，占位到内容之间不跳变。
//! 描述写成 `list/<排布><筛选框数>.<列数><标记>`，有统计卡片时后面再接 `.<卡片数>`，由 `web/src/runtime/ui/route-skeleton.ts` 解析。

use super::Table;
use crate::sdui::RouteSkeleton;
use crate::sdui::table::filter::FiltersLayout;

/// 再多的列在占位里只剩细条，真实表格此时也已横向滚动。
const MAX_COLUMNS: usize = 10;

impl Table {
    /// 与这张表同形的列表占位：筛选排布、筛选框数、列数、勾选框、图片列与页签条都取自这张表。
    pub fn route_skeleton(&self) -> RouteSkeleton {
        self.list_skeleton(0, !self.toolbar.tabs.is_empty(), 0, true, false)
    }

    /// `stats` 是表格上方的统计卡片数，`row_actions` 是表格之外另加的操作列数，`create` 是页头有没有新建按钮，`page` 是按列表页排页签与搜索框；它们与页签由列表页在渲染时才加上。
    pub(crate) fn list_skeleton(
        &self,
        stats: usize,
        tabs: bool,
        row_actions: usize,
        create: bool,
        page: bool,
    ) -> RouteSkeleton {
        let toolbar = &self.toolbar;
        let query = toolbar.filters_layout == FiltersLayout::Query;
        let advanced = toolbar.filters.iter().any(|filter| filter.is_advanced());
        let basic = toolbar
            .filters
            .iter()
            .filter(|filter| !filter.is_advanced())
            .count();
        let (area, fields, folded) = if query && (toolbar.searchable || !toolbar.filters.is_empty())
        {
            let fields = basic + usize::from(toolbar.searchable);
            let shown = if advanced {
                fields
            } else {
                fields.min(toolbar.visible_filter_count)
            };
            ('q', shown, advanced || shown < fields)
        } else if toolbar.filters.is_empty() {
            ('n', 0, false)
        } else if toolbar.filters_layout == FiltersLayout::Panel {
            ('p', 0, false)
        } else {
            ('b', basic, false)
        };
        let shown = self
            .columns
            .iter()
            .filter(|column| !column.column().hidden_by_default)
            .count();
        let columns = (shown + row_actions).clamp(1, MAX_COLUMNS);
        let flags: String = [
            (tabs, 't'),
            (toolbar.searchable, 'f'),
            (folded, 'e'),
            (self.rows.selectable, 'k'),
            (
                self.columns.iter().any(|column| column.shows_thumbnail()),
                'm',
            ),
            (create, 'c'),
            (page, 'l'),
        ]
        .into_iter()
        .filter_map(|(on, flag)| on.then_some(flag))
        .collect();
        let stats = if stats == 0 {
            String::new()
        } else {
            format!(".{stats}")
        };
        RouteSkeleton::Shape(format!("list/{area}{fields}.{columns}{flags}{stats}").into())
    }
}
