use super::{IntoLabel, Panel};
use crate::sdui::{ContentWidth, NavigationMode, PanelLayout, RouteSkeleton};

/// `fly::panel::Layout` 的无冲突别名，与 `page::DocumentLayout` 区分后台导航布局与文档壳。
pub type PanelShellLayout = Layout;

/// Panel 外壳的布局，由应用在注册时定下，最终用户不能切换。
/// 三种导航摆放：`side` 是侧栏导航（缺省），`top` 把导航横排在顶栏，`mix` 顶栏放一级、侧栏放当前一级下的条目，一级是 [`Panel::group`] 声明的分组与没有分组的条目。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    mode: NavigationMode,
    collapsed_sidebar: bool,
    fixed_header: bool,
    tabs_bar: bool,
    width: ContentWidth,
    narrow_forms: bool,
}

impl Layout {
    pub const fn side() -> Self {
        Self::with_mode(NavigationMode::Side)
    }

    pub const fn top() -> Self {
        Self::with_mode(NavigationMode::Top)
    }

    pub const fn mix() -> Self {
        Self::with_mode(NavigationMode::Mix)
    }

    const fn with_mode(mode: NavigationMode) -> Self {
        Self {
            mode,
            collapsed_sidebar: false,
            fixed_header: true,
            tabs_bar: false,
            width: ContentWidth::Wide,
            narrow_forms: false,
        }
    }

    /// 侧栏缺省收成图标列，用户展开后的偏好仍记在浏览器本地。`top` 没有桌面侧栏，这一项不起作用。
    pub const fn collapsed_sidebar(mut self) -> Self {
        self.collapsed_sidebar = true;
        self
    }

    /// 顶栏缺省固定在视口顶部；关掉后随页面滚动。
    pub const fn without_fixed_header(mut self) -> Self {
        self.fixed_header = false;
        self
    }

    /// 顶栏下放多标签页栏，记录本 Panel 打开过的页面，只切换地址，不保活页面。
    pub const fn tabs_bar(mut self) -> Self {
        self.tabs_bar = true;
        self
    }

    /// 内容区最大宽度，缺省 `ContentWidth::Wide`；`ContentWidth::Full` 铺满。
    pub const fn width(mut self, width: ContentWidth) -> Self {
        self.width = width;
        self
    }

    /// `ContentWidth::Full` 下新建、编辑等表单页缺省铺满内容区；开了它表单页回到居中窄列，列表、详情与仪表盘照样铺满。
    pub const fn narrow_forms(mut self) -> Self {
        self.narrow_forms = true;
        self
    }

    pub(super) const fn mode(self) -> NavigationMode {
        self.mode
    }

    /// `tracked` 为 `false` 时本页不放多标签页栏，不被记成一个标签。
    pub(super) fn apply(self, layout: PanelLayout, panel: &str, tracked: bool) -> PanelLayout {
        let mut layout = layout
            .navigation_mode(self.mode)
            .width(self.width)
            .sidebar_scope(panel);
        if !self.fixed_header {
            layout = layout.without_fixed_header();
        }
        if self.collapsed_sidebar {
            layout = layout.collapsed_sidebar();
        }
        if self.narrow_forms {
            layout = layout.narrow_forms();
        }
        if self.tabs_bar && tracked {
            layout = layout.tabs_bar_scope(panel);
        }
        layout
    }
}

impl Default for Layout {
    fn default() -> Self {
        Self::side()
    }
}

impl Panel {
    pub fn layout(mut self, layout: Layout) -> Self {
        self.shared.layout = layout;
        self
    }

    /// 给刚注册的那个页面（`page`、`authorized_page`、`hidden_page`）声明导航往返时的占位形状；
    /// Resource 与 `dashboard` 已自带声明，自定义页面按真实版式选 `Detail`、`Dashboard` 或 `TabbedForm`。
    /// 推荐优先使用显式绑定的 [`Panel::page_with_skeleton`] 避免链式顺序敏感；若在尚未注册任何条目时调用会记录警告并忽略。
    pub fn skeleton(mut self, skeleton: RouteSkeleton) -> Self {
        if let Some(entry) = self.shared.entries.last_mut() {
            entry.skeleton = Some(skeleton);
        } else {
            tracing::warn!(
                target: "kxed::livecell",
                panel = %self.shared.id,
                "Panel::skeleton called before registering any page; skeleton was ignored — use Panel::page_with_skeleton instead"
            );
        }
        self
    }

    /// 为刚注册的页面（`page`、`authorized_page`、`hidden_page`、`dashboard`、`page_schema`、`resource`、`relation` 或 `cluster`）
    /// 开启事件拒权清空：内页事件返回 `LiveError::forbidden` 时清空内页、展示 `ResultView::forbidden`，同时保留拒绝回执。
    pub fn clear_on_forbidden_event(mut self) -> Self {
        let Some(start) = self.last_entry_start else {
            tracing::warn!(
                target: "kxed::livecell",
                panel = %self.shared.id,
                "Panel::clear_on_forbidden_event called before registering any page; option was ignored"
            );
            return self;
        };
        for entry in &mut self.shared.entries[start..] {
            entry.clear_on_forbidden_event = true;
        }
        self
    }

    /// 把 `entries` 里注册的导航条目归进一个分组：侧栏里是带标题的一段，`mix` 布局里是顶栏的一个一级入口。
    /// `label` 与 `page` 的名字同一种写法，可带图标；没有归组的条目在无标题的缺省组里。分组按第一次出现的位置排列。
    pub fn group(mut self, label: impl IntoLabel, entries: impl FnOnce(Self) -> Self) -> Self {
        self.shared.groups.push(label.into_label());
        let outer = self.group.replace(self.shared.groups.len() - 1);
        let mut panel = entries(self);
        panel.group = outer;
        panel
    }
}

/// 分组的稳定 key，侧栏折叠状态、morph 与 `mix` 顶栏的一级入口都用它。
pub(super) fn group_key(index: usize) -> String {
    format!("fly-group-{index}")
}
