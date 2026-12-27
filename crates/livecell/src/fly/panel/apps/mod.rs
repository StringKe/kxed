//! 侧栏多应用切换器：配合多后台 SSO（`FlySsoConfig`）与 `MeshIam` 在多个 Fly 后台之间跳转，支持一级分类、二级折叠目录与多模式自适应。
//! 链接一律走浏览器原生整页跳转（不挂 `data-livecell-navigate`），避免跨应用 Livecell 拦截导致卡死。
//! 可见应用 `<= 1` 时返回 `None` 退化为侧栏静态品牌；孤立单一父目录自动扁平提升，含当前应用的目录默认展开。

mod render;
mod tree;

use crate::sdui::{Brand, IntoIcon, PreEscaped, RenderCtx, SchemaNode};

/// 多应用切换器的展示形态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppSwitcherMode {
    /// 默认自适应：按应用总数、分类数量与是否存在二级折叠目录自动选择最合适形态。
    #[default]
    Auto,
    /// 紧凑分组下拉菜单（无搜索框，适合少量应用或极简侧栏）。
    Menu,
    /// 带实时客户端搜索与分类折叠的紧凑面板（适合中大规模或含二级目录的应用）。
    Panel,
    /// 宽屏分类应用网格 + 搜索 + 二级目录折叠（适合 10+ 核心后台 + 裂变站矩阵）。
    Launcher,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResolvedMode {
    Menu,
    Panel,
    Launcher,
}

impl ResolvedMode {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Menu => "menu",
            Self::Panel => "panel",
            Self::Launcher => "launcher",
        }
    }

    pub(super) const fn searchable(self) -> bool {
        !matches!(self, Self::Menu)
    }
}

/// 侧栏多应用切换器里的一个应用入口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppLink {
    name: String,
    url: String,
    slug: Option<String>,
    description: Option<String>,
    icon: Option<PreEscaped<String>>,
    category: Option<String>,
    parent: Option<String>,
    order: i32,
    active: bool,
}

impl AppLink {
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            url: url.into(),
            slug: None,
            description: None,
            icon: None,
            category: None,
            parent: None,
            order: 0,
            active: false,
        }
    }

    pub fn slug(mut self, slug: impl Into<String>) -> Self {
        self.slug = normalize_opt(slug.into());
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = normalize_opt(description.into());
        self
    }

    pub fn icon(mut self, icon: impl IntoIcon) -> Self {
        self.icon = Some(icon.into_icon());
        self
    }

    /// 设置一级分类分组名（如「身份与底座」「增长核心」），空白字符串归一化为 `None`。
    pub fn category(mut self, category: impl Into<String>) -> Self {
        self.category = normalize_opt(category.into());
        self
    }

    /// 设置二级可折叠目录名（如「MiniApp 裂变站」），同分类同父级的应用自动收敛进默认折叠子目录。
    pub fn parent(mut self, parent: impl Into<String>) -> Self {
        self.parent = normalize_opt(parent.into());
        self
    }

    /// 设置排序权重（升序，默认 `0`；相同权重保持传入顺序）。
    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    pub fn active(mut self) -> Self {
        self.active = true;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn slug_text(&self) -> Option<&str> {
        self.slug.as_deref()
    }

    pub fn description_text(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub fn icon_html(&self) -> Option<&PreEscaped<String>> {
        self.icon.as_ref()
    }

    pub fn category_text(&self) -> Option<&str> {
        self.category.as_deref()
    }

    pub fn parent_text(&self) -> Option<&str> {
        self.parent.as_deref()
    }

    pub const fn sort_order(&self) -> i32 {
        self.order
    }

    pub const fn is_active(&self) -> bool {
        self.active
    }
}

fn normalize_opt(raw: String) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else if trimmed.len() == raw.len() {
        Some(raw)
    } else {
        Some(trimmed.to_owned())
    }
}

pub(super) fn resolve_mode(
    mode: AppSwitcherMode,
    apps: &[AppLink],
    has_folders: bool,
) -> ResolvedMode {
    match mode {
        AppSwitcherMode::Menu => ResolvedMode::Menu,
        AppSwitcherMode::Panel => ResolvedMode::Panel,
        AppSwitcherMode::Launcher => ResolvedMode::Launcher,
        AppSwitcherMode::Auto => {
            let total = apps.len();
            let mut distinct_categories: Vec<&str> = Vec::new();
            for app in apps {
                if let Some(cat) = app.category_text()
                    && !distinct_categories.contains(&cat)
                {
                    distinct_categories.push(cat);
                }
            }
            if total >= 10 || (distinct_categories.len() >= 3 && total >= 8) {
                ResolvedMode::Launcher
            } else if total >= 6 || has_folders || distinct_categories.len() >= 2 {
                ResolvedMode::Panel
            } else {
                ResolvedMode::Menu
            }
        }
    }
}

pub(in crate::fly::panel) fn render(
    ctx: &RenderCtx<'_>,
    brand: &Brand,
    apps: &[AppLink],
    mode: AppSwitcherMode,
    launcher_url: Option<&str>,
) -> Option<SchemaNode> {
    render::render(ctx, brand, apps, mode, launcher_url)
}
