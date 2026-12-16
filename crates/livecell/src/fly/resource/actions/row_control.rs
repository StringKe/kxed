use super::ResourceAction;
use crate::fly::resource::feedback::delete_confirm_as;
use crate::fly::resource::ACTION_DELETE;
use crate::sdui::{
    Action, ActionChrome, Closure, ClosureCtx, Color, Link, Menu, MenuItem, Modal,
    OverlayPlacement, Popconfirm, PositionDefault, RenderSink, RouteSkeleton, SchemaComponent,
    Size, ToggleAction, Variant,
};
use serde_json::Value;
use std::sync::Arc;

/// 列表行的删除：按行裁决是否出现，确认用 Popconfirm。
pub(crate) struct RowDelete {
    pub(super) label: String,
    pub(super) recoverable: bool,
    pub(super) method: String,
    pub(super) allowed: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

impl RowDelete {
    pub fn new(
        label: String,
        recoverable: bool,
        allowed: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            label,
            recoverable,
            method: ACTION_DELETE.to_owned(),
            allowed: Arc::new(allowed),
        }
    }

    pub fn method(mut self, method: impl Into<String>) -> Self {
        let method = method.into();
        if !method.is_empty() {
            self.method = method;
        }
        self
    }
}

/// 列表行的「查看」与「编辑」：按行给出带返回地址的页面地址，`None` 的行（没有对应权限）不出现。
pub(crate) struct RowLink {
    label: &'static str,
    skeleton: RouteSkeleton,
    /// 「查看」只陪着别的行操作出现：名称链接已经能进详情，只读列表不为它单开操作列。
    pub(super) accompanies: bool,
    url: Arc<RowUrl>,
}

type RowUrl = dyn Fn(&str) -> Option<String> + Send + Sync;

impl RowLink {
    pub fn view(url: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            label: "fly-view",
            skeleton: RouteSkeleton::Detail,
            accompanies: true,
            url: Arc::new(url),
        }
    }

    pub fn view_standalone(url: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            label: "fly-view",
            skeleton: RouteSkeleton::Detail,
            accompanies: false,
            url: Arc::new(url),
        }
    }

    pub fn edit(url: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            label: "fly-edit",
            skeleton: RouteSkeleton::Form,
            accompanies: false,
            url: Arc::new(url),
        }
    }

    pub(super) fn link(&self, id: &str) -> Option<Link> {
        let url = (self.url)(id)?;
        Some(
            Link::make(crate::fly::i18n::msg(self.label), url)
                .skeleton(self.skeleton)
                .subtle()
                .color(Color::Gray)
                .size(Size::Sm),
        )
    }
}

pub(super) enum RowControl {
    Link(Box<Link>),
    Action(Box<Action>),
    Popconfirm(Box<Popconfirm>),
    Toggle(Box<ToggleAction>, String, String, Vec<Value>),
}

impl RowControl {
    pub(super) fn is_rendered(&self, ctx: &ClosureCtx<'_>) -> bool {
        match self {
            Self::Link(link) => link.is_rendered(ctx),
            Self::Action(action) => action.is_rendered(ctx),
            Self::Popconfirm(pop) => pop.chrome.is_rendered(ctx),
            Self::Toggle(toggle, ..) => toggle.is_rendered(ctx),
        }
    }

    pub(super) fn render_inline(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        match self {
            Self::Link(link) => link.render_schema(ctx, sink),
            Self::Action(action) => action.render_schema(ctx, sink),
            Self::Popconfirm(pop) => pop.render_schema(ctx, sink),
            Self::Toggle(toggle, method, key, args) => {
                if toggle.name_with(ctx) == *method {
                    toggle.render_schema(ctx, sink);
                    return;
                }
                match resolve_toggle_control(
                    toggle,
                    method.clone(),
                    key.clone(),
                    args.clone(),
                    OverlayPlacement::Start,
                    true,
                    ctx,
                ) {
                    ResolvedControl::Action(action) => action.render_schema(ctx, sink),
                    ResolvedControl::Popconfirm(pop) => pop.render_schema(ctx, sink),
                }
            }
        }
    }

    pub(super) fn into_menu_item(self, ctx: &ClosureCtx<'_>) -> MenuItem {
        match self {
            Self::Link(link) => MenuItem::link(*link),
            Self::Action(action) => MenuItem::action(*action),
            Self::Popconfirm(pop) => MenuItem::popconfirm(*pop),
            Self::Toggle(toggle, method, key, args) => {
                match resolve_toggle_control(
                    &toggle,
                    method,
                    key,
                    args,
                    OverlayPlacement::Start,
                    false,
                    ctx,
                ) {
                    ResolvedControl::Action(action) => MenuItem::action(*action),
                    ResolvedControl::Popconfirm(pop) => MenuItem::popconfirm(*pop),
                }
            }
        }
    }
}

pub(super) enum ResolvedControl {
    Action(Box<Action>),
    Popconfirm(Box<Popconfirm>),
}

pub(super) fn build_row_control(
    action: &ResourceAction,
    method: String,
    key: String,
    arguments: Vec<Value>,
    ghost_sm: bool,
    default_placement: OverlayPlacement,
) -> RowControl {
    if let Some(toggle) = &action.toggle {
        let mut toggle = toggle.clone().row_bound(key.clone(), arguments.clone());
        *toggle.chrome_mut() = action.resolved_chrome(toggle.chrome().clone());
        if ghost_sm {
            row_subtle(toggle.chrome_mut());
        }
        return RowControl::Toggle(Box::new(toggle), method, key, arguments);
    }
    if let Some(pop_cfg) = &action.popconfirm {
        let chrome = action.resolved_chrome(action.action.chrome().clone());
        let mut pop = pop_cfg
            .build(method, chrome, default_placement)
            .row_bound(key, arguments);
        if ghost_sm {
            row_subtle(&mut pop.chrome);
        }
        return RowControl::Popconfirm(Box::new(pop));
    }
    if let Some(custom) = &action.custom_popconfirm {
        let mut pop = custom.clone().row_bound(key, arguments);
        pop.chrome = if action.chrome_configured {
            action.resolved_chrome(action.action.chrome().clone())
        } else {
            action.resolved_chrome(pop.chrome)
        };
        if ghost_sm {
            row_subtle(&mut pop.chrome);
        }
        return RowControl::Popconfirm(Box::new(pop));
    }
    let mut act = action
        .action
        .clone()
        .action(method)
        .key(key)
        .arguments(arguments);
    *act.chrome_mut() = action.resolved_chrome(act.chrome().clone());
    if ghost_sm {
        row_subtle(act.chrome_mut());
    }
    RowControl::Action(Box::new(act))
}

/// 表格行内操作的位置默认：没写变体与尺寸的画成小号 subtle，调用方显式写的照写照画，颜色不受位置影响。
const ROW_DEFAULT: PositionDefault = PositionDefault {
    variant: Variant::Subtle,
    size: Size::Sm,
};

fn row_subtle(chrome: &mut ActionChrome) {
    chrome.position_default = ROW_DEFAULT;
}

pub(super) fn resolve_toggle_control(
    toggle: &ToggleAction,
    method: String,
    key: String,
    arguments: Vec<Value>,
    placement: OverlayPlacement,
    ghost_sm: bool,
    ctx: &ClosureCtx<'_>,
) -> ResolvedControl {
    let res = toggle.resolve_toggle(ctx);
    let mut chrome = toggle.chrome().clone();
    chrome.label = Closure::value(res.label);
    chrome.color = Closure::value(res.color);
    if ghost_sm {
        row_subtle(&mut chrome);
    }
    if let Some(title) = res.confirm_title {
        if !res.use_modal {
            let mut pop = Popconfirm::make(method)
                .title(title)
                .confirm_color(res.confirm_color)
                .placement(placement)
                .row_bound(key, arguments);
            pop.chrome = chrome;
            if let Some(desc) = res.confirm_description {
                pop = pop.description(desc);
            }
            return ResolvedControl::Popconfirm(Box::new(pop));
        }
        let mut modal = Modal::make(title).color(res.confirm_color);
        if let Some(desc) = res.confirm_description {
            modal = modal.description(desc);
        }
        let mut act = Action::make(method)
            .key(key)
            .arguments(arguments)
            .modal(modal);
        *act.chrome_mut() = chrome;
        return ResolvedControl::Action(Box::new(act));
    }
    let mut act = Action::make(method).key(key).arguments(arguments);
    *act.chrome_mut() = chrome;
    ResolvedControl::Action(Box::new(act))
}

/// 不设 size：触发按钮由表格行内样式压到 compact 档，菜单项与页头「更多」同为 md 档。
pub(super) fn more(id: &str, prefix: &str) -> Menu {
    Menu::make(crate::fly::i18n::msg("fly-more"))
        .key(format!("{prefix}-{id}"))
        .color(Color::Gray)
        .subtle()
}

/// 行内删除的触发按钮是中性色，常驻红色只留给确认气泡里的确认键；操作列在行尾，向行首展开才留在视口内。
pub(super) fn row_delete(delete: &RowDelete, id: &str, suffix: &str) -> Popconfirm {
    delete_confirm_as(
        delete.method.clone(),
        delete.label.clone(),
        delete.recoverable,
    )
    .color(Color::Gray)
    .subtle()
    .size(Size::Sm)
    .placement(OverlayPlacement::Start)
    .key(format!("{}:{id}{suffix}", delete.method))
    .arguments([Value::String(id.to_string())])
}
