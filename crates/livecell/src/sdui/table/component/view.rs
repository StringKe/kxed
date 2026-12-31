//! 视图构造项：树形与展开行、列设置、密度、固定表头与横向滚动、加载骨架与无权限态。

use super::Table;
use crate::sdui::RenderSink;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::table::query::TableDensity;
use crate::sdui::table::records::Record;
use serde_json::Value;
use std::sync::{Arc, LazyLock};

/// 展开行的渲染闭包。`detail` 是 `RecordSource::detail` 在 mount 或 event 里预取的数据，闭包是同步的，嵌套子表用 `TableState::preloaded` 建状态，详情用 `Infolist` 直接渲染。
pub type ExpandRender = Arc<dyn Fn(&ExpandedRow<'_>, &mut RenderSink<'_>) + Send + Sync>;

/// 展开区的求值材料。
pub struct ExpandedRow<'a> {
    pub ctx: ClosureCtx<'a>,
    pub record: &'a Record,
    pub detail: &'a Value,
}

pub(crate) struct TableView {
    pub expand: Option<ExpandRender>,
    pub expand_label: Closure<String>,
    pub collapse_label: Closure<String>,
    pub expand_all_label: Closure<String>,
    pub collapse_all_label: Closure<String>,
    pub tree_indent: String,
    pub density: TableDensity,
    pub density_select: bool,
    pub density_label: Closure<String>,
    pub density_labels: [Closure<String>; 3],
    /// `None` 是作者没写，渲染时按需自动决定（仅当存在默认隐藏列、开启列排序/固定或 URL 已带列勾选时显示）；只读静态表不接事件，建表时就关闭。
    pub column_settings: Option<bool>,
    pub reorderable_columns: bool,
    pub pinnable_columns: bool,
    pub stack_narrow: bool,
    pub move_column_labels: (Closure<String>, Closure<String>),
    pub max_height: Option<String>,
    pub sticky_header: bool,
    pub sticky_header_offset: Option<String>,
    pub scroll_x_enabled: bool,
    pub min_width: Option<String>,
    pub sticky_actions: bool,
    pub fixed_actions: Option<String>,
    pub skeleton_rows: u32,
    pub loading_label: Closure<String>,
    pub forbidden_heading: Closure<String>,
    pub default_name: Option<String>,
    pub heading: Option<String>,
    pub heading_badge: Option<String>,
    /// 缺省为表格图标。
    pub heading_icon: Option<crate::sdui::PreEscaped<String>>,
}

impl TableView {
    pub(super) fn new() -> Self {
        static EXPAND_ROW: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-expand-row"));
        static COLLAPSE_ROW: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-collapse-row"));
        static EXPAND_ALL: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-expand-all"));
        static COLLAPSE_ALL: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-collapse-all"));
        static DENSITY: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-density"));
        static DENSITY_LARGE: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-density-large"));
        static DENSITY_MIDDLE: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-density-middle"));
        static DENSITY_SMALL: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-density-small"));
        static MOVE_LEFT: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-move-left"));
        static MOVE_RIGHT: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-move-right"));
        static LOADING: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-loading"));
        static FORBIDDEN: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-forbidden"));
        Self {
            expand: None,
            expand_label: EXPAND_ROW.clone(),
            collapse_label: COLLAPSE_ROW.clone(),
            expand_all_label: EXPAND_ALL.clone(),
            collapse_all_label: COLLAPSE_ALL.clone(),
            tree_indent: "1.25rem".to_string(),
            density: TableDensity::Middle,
            density_select: false,
            density_label: DENSITY.clone(),
            density_labels: [
                DENSITY_LARGE.clone(),
                DENSITY_MIDDLE.clone(),
                DENSITY_SMALL.clone(),
            ],
            column_settings: None,
            reorderable_columns: false,
            pinnable_columns: false,
            stack_narrow: false,
            move_column_labels: (MOVE_LEFT.clone(), MOVE_RIGHT.clone()),
            max_height: None,
            sticky_header: false,
            sticky_header_offset: None,
            scroll_x_enabled: true,
            min_width: None,
            sticky_actions: true,
            fixed_actions: None,
            skeleton_rows: 5,
            loading_label: LOADING.clone(),
            forbidden_heading: FORBIDDEN.clone(),
            default_name: None,
            heading: None,
            heading_badge: None,
            heading_icon: None,
        }
    }
}

impl Table {
    /// 可展开行：每行前加一个展开按钮，展开区跨满整行。展开集合由服务端持有，写在 `$table.<表>.details`；展开时 `RecordSource::detail` 在 event 里预取数据，渲染闭包只读结果。
    pub fn expandable(
        mut self,
        render: impl Fn(&ExpandedRow<'_>, &mut RenderSink<'_>) + Send + Sync + 'static,
    ) -> Self {
        self.view.expand = Some(Arc::new(render));
        self
    }

    pub fn expand_labels(
        mut self,
        expand: impl IntoClosure<String>,
        collapse: impl IntoClosure<String>,
    ) -> Self {
        self.view.expand_label = expand.into_closure();
        self.view.collapse_label = collapse.into_closure();
        self
    }

    pub fn expand_all_labels(
        mut self,
        expand: impl IntoClosure<String>,
        collapse: impl IntoClosure<String>,
    ) -> Self {
        self.view.expand_all_label = expand.into_closure();
        self.view.collapse_all_label = collapse.into_closure();
        self
    }

    /// 树形表格每一层的缩进，写成 CSS 长度。
    pub fn tree_indent(mut self, indent: impl Into<String>) -> Self {
        self.view.tree_indent = indent.into();
        self
    }

    /// 默认密度，缺省 `TableDensity::Middle`。用户在密度下拉里的选择写进 URL 的 `<表>_density`，优先于它。
    pub fn density(mut self, density: TableDensity) -> Self {
        self.view.density = density;
        self
    }

    /// 在工具条里放一个密度下拉：large、middle、small 三档。
    pub fn with_density_select(mut self) -> Self {
        self.view.density_select = true;
        self
    }

    pub fn density_labels(
        mut self,
        label: impl IntoClosure<String>,
        options: [Closure<String>; 3],
    ) -> Self {
        self.view.density_label = label.into_closure();
        self.view.density_labels = options;
        self
    }

    /// 列设置面板里给每列加上左移与右移按钮，顺序写进 URL 的 `<表>_order`。
    pub fn reorderable_columns(mut self) -> Self {
        self.view.reorderable_columns = true;
        self
    }

    /// 工具条总是放「列设置」面板。不写时只在用得上时放：有默认隐藏的可切换列、开了列排序或列固定，或地址里已带列勾选。
    pub fn with_column_settings(mut self) -> Self {
        self.view.column_settings = Some(true);
        self
    }

    /// 工具条不放「列设置」面板，列显隐与顺序固定为作者声明的样子。
    pub fn without_column_settings(mut self) -> Self {
        self.view.column_settings = Some(false);
        self
    }

    /// 在工具条展示列管理面板，允许运行时把任意列固定到左侧、右侧或取消固定。
    pub fn pinnable_columns(mut self) -> Self {
        self.view.pinnable_columns = true;
        self
    }

    pub fn move_column_labels(
        mut self,
        earlier: impl IntoClosure<String>,
        later: impl IntoClosure<String>,
    ) -> Self {
        self.view.move_column_labels = (earlier.into_closure(), later.into_closure());
        self
    }

    /// 窄屏（36rem 以下）每行排成一张卡片：第一个未被 `hidden_on_narrow` 收起的列做标题，其余列写成「列名 值」，行操作排在卡片底部。
    /// 手机上不必横向滚动就能读到每一列；表头在这个宽度下收起，排序在宽屏表头与列设置里操作。
    pub fn stacked_on_narrow(mut self) -> Self {
        self.view.stack_narrow = true;
        self
    }

    /// 固定表头：表格区域最高这么高，超出部分在区域内纵向滚动，表头贴在顶部。
    pub fn max_height(mut self, height: impl Into<String>) -> Self {
        self.view.max_height = Some(height.into());
        self
    }

    /// 表头随页面滚动吸顶，默认关闭。横向滚动与固定列照常可用；设了 `max_height` 的表格在自己的滚动区里吸顶，不跟页面。
    /// 依赖浏览器的单轴滚动容器（`@supports named-feature(single-axis-scroll-container)`），不支持时表头随页面滚走。
    pub fn sticky_header(mut self) -> Self {
        self.view.sticky_header = true;
        self
    }

    /// 页面滚动吸顶时表头距视口顶部的距离，例如固定页头的高度；缺省 0，Panel 内缺省为顶栏高度 `--kxed-topbar-height`。
    pub fn sticky_header_offset(mut self, offset: impl Into<String>) -> Self {
        self.view.sticky_header_offset = Some(offset.into());
        self
    }

    /// 横向滚动：表格至少这么宽，区域内横向滚动，固定列贴边并在滚动时显示阴影。
    pub fn scroll_x(mut self, min_width: impl Into<String>) -> Self {
        self.view.scroll_x_enabled = true;
        self.view.min_width = Some(min_width.into());
        self
    }

    /// 关闭默认横向滚动容器行为，仅在声明了 `scroll_x` 或固定列时启用。
    pub fn without_scroll_x(mut self) -> Self {
        self.view.scroll_x_enabled = false;
        self.view.min_width = None;
        self
    }

    /// 开启行动作列右固定（宽表默认开启）。
    pub fn sticky_actions(mut self) -> Self {
        self.view.sticky_actions = true;
        self
    }

    /// 关闭行动作列默认右固定。
    pub fn without_sticky_actions(mut self) -> Self {
        self.view.sticky_actions = false;
        self.view.fixed_actions = None;
        self
    }

    /// 行动作列贴在右侧，`width` 是它的列宽，右侧固定列据此排在它的左边。
    pub fn fixed_actions(mut self, width: impl Into<String>) -> Self {
        self.view.sticky_actions = true;
        self.view.fixed_actions = Some(width.into());
        self
    }

    /// 首屏尚未取回数据时渲染几行骨架。
    pub fn skeleton_rows(mut self, rows: u32) -> Self {
        self.view.skeleton_rows = rows.clamp(1, 20);
        self
    }

    pub fn loading_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.view.loading_label = label.into_closure();
        self
    }

    /// 无权限态的标题，说明文字取自 `RecordError::forbidden` 的文案。
    pub fn forbidden_heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.view.forbidden_heading = heading.into_closure();
        self
    }

    /// 没有 `caption` 时表格与滚动区的可访问名称，资源列表页传页头标题。
    pub(crate) fn default_name(mut self, name: impl Into<String>) -> Self {
        self.view.default_name = Some(name.into());
        self
    }

    /// 标题带起始侧的标题，同时是表格与滚动区的可访问名称；空串按没有处理。
    #[cfg(feature = "fly")]
    pub(crate) fn heading(mut self, heading: impl Into<String>) -> Self {
        self.view.heading = Some(heading.into()).filter(|text| !text.is_empty());
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn heading_badge(mut self, text: impl Into<String>) -> Self {
        self.view.heading_badge = Some(text.into()).filter(|text| !text.is_empty());
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn heading_icon(mut self, icon: crate::sdui::PreEscaped<String>) -> Self {
        self.view.heading_icon = Some(icon);
        self
    }
}
