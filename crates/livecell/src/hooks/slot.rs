use std::borrow::Cow;

/// 统一渲染钩子槽位标识：9 大内置强类型域 + 插件自定义扩展点。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RenderHookSlot {
    Document(DocumentHook),
    Shell(ShellHook),
    Page(PageHook),
    Account(AccountHook),
    Resource(ResourceHook),
    Table(TableHook),
    Form(FormHook),
    Dashboard(DashboardHook),
    Overlay(OverlayHook),
    Custom(Cow<'static, str>),
}

impl RenderHookSlot {
    /// 声明自定义扩展槽位，推荐 `<namespace>:<domain>.<point>` 格式。
    pub fn custom(name: impl Into<Cow<'static, str>>) -> Self {
        Self::Custom(name.into())
    }

    pub const fn is_document(&self) -> bool {
        matches!(self, Self::Document(_))
    }
}

macro_rules! impl_slot_from {
    ($($variant:ident($ty:ty)),* $(,)?) => {
        $(
            impl From<$ty> for RenderHookSlot {
                fn from(hook: $ty) -> Self {
                    Self::$variant(hook)
                }
            }
        )*
    };
}

impl_slot_from!(
    Document(DocumentHook),
    Shell(ShellHook),
    Page(PageHook),
    Account(AccountHook),
    Resource(ResourceHook),
    Table(TableHook),
    Form(FormHook),
    Dashboard(DashboardHook),
    Overlay(OverlayHook),
);

/// 文档层槽位（8 个），同时覆盖动态 `Layout::document` 与静态 `Layout::static_document`。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DocumentHook {
    HeadStart,
    HeadEnd,
    StylesBefore,
    StylesAfter,
    ScriptsBefore,
    ScriptsAfter,
    BodyStart,
    BodyEnd,
}

/// 外壳与导航层槽位（28 个），覆盖 PageLayout / AppLayout / PanelLayout / Shell / PanelFrame。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShellHook {
    LayoutStart,
    LayoutEnd,
    TopbarBefore,
    TopbarAfter,
    TopbarStart,
    TopbarLogoBefore,
    TopbarLogoAfter,
    TopbarEndStart,
    TopbarEnd,
    GlobalSearchBefore,
    GlobalSearchAfter,
    TenantMenuBefore,
    TenantMenuAfter,
    UserMenuBefore,
    UserMenuAfter,
    UserMenuProfileBefore,
    UserMenuProfileAfter,
    TopNavStart,
    TopNavEnd,
    TabsBarBefore,
    TabsBarAfter,
    SidebarStart,
    SidebarLogoBefore,
    SidebarLogoAfter,
    SidebarNavStart,
    SidebarNavEnd,
    SidebarFooter,
    Footer,
}

/// 通用页面层槽位（14 个），覆盖 PageLayout / ResourcePage / PageHeader / SimplePage / Error。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageHook {
    ContentBefore,
    ContentAfter,
    PageStart,
    PageEnd,
    HeaderBefore,
    HeaderAfter,
    HeaderActionsBefore,
    HeaderActionsAfter,
    SubNavigationBefore,
    SubNavigationAfter,
    SimplePageStart,
    SimplePageEnd,
    ErrorPageBefore,
    ErrorPageAfter,
}

/// 认证与账户层槽位（8 个），配合 `HookScope::AccountPage` 覆盖全部 12 个账户页。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccountHook {
    PageBefore,
    PageAfter,
    FormBefore,
    FormAfter,
    FormActionsBefore,
    FormActionsAfter,
    WorkspaceNavBefore,
    WorkspaceNavAfter,
}

/// 资源 CRUD 与嵌套关联层槽位（14 个），覆盖 List / Create / Edit / View / EmbeddedRelations。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceHook {
    ListBefore,
    ListHeaderWidgetsAfter,
    ListAfter,
    CreateFormBefore,
    CreateFormAfter,
    EditFormBefore,
    EditFormAfter,
    ViewBefore,
    ViewDetailAfter,
    ViewAfter,
    RelationsBefore,
    RelationsTabsStart,
    RelationsTabsEnd,
    RelationsAfter,
}

/// 表格层槽位（16 个）。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TableHook {
    WrapBefore,
    WrapAfter,
    TabsBefore,
    TabsAfter,
    ToolbarStart,
    ToolbarSearchBefore,
    ToolbarSearchAfter,
    ToolbarEnd,
    FilterIndicatorsBefore,
    FilterIndicatorsAfter,
    SelectionBarActionsBefore,
    SelectionBarActionsAfter,
    ContentBefore,
    ContentAfter,
    EmptyStateActionsBefore,
    PaginationBefore,
}

/// 表单与详情层槽位（8 个）。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormHook {
    FieldsBefore,
    FieldsAfter,
    ActionsBefore,
    ActionsStart,
    ActionsEnd,
    ActionsAfter,
    InfolistBefore,
    InfolistAfter,
}

/// 仪表盘与 Widget 层槽位（8 个）。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DashboardHook {
    FiltersBefore,
    FiltersAfter,
    HeaderWidgetsBefore,
    HeaderWidgetsAfter,
    FooterWidgetsBefore,
    FooterWidgetsAfter,
    WidgetBodyBefore,
    WidgetFooterAfter,
}

/// 弹窗、抽屉与通知层槽位（8 个）。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverlayHook {
    ModalBodyBefore,
    ModalBodyAfter,
    ModalFooterBefore,
    ModalFooterAfter,
    DrawerBodyBefore,
    DrawerBodyAfter,
    NotificationListBefore,
    NotificationItemAfter,
}
