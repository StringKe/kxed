use super::ResourceAction;
use crate::fly::resource::ACTION_DELETE;
use crate::fly::resource::feedback::delete_confirm_as;
use crate::sdui::{
    Action, Closure, ClosureCtx, Color, Link, Menu, MenuItem, Modal, OverlayPlacement, Popconfirm,
    RenderSink, RouteSkeleton, SchemaComponent, ToggleAction,
};
use serde_json::Value;
use std::sync::Arc;

/// 列表行的删除：按行裁决是否出现，确认用 Modal。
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
    url: Arc<RowUrl>,
}

type RowUrl = dyn Fn(&str) -> Option<String> + Send + Sync;

impl RowLink {
    pub fn view(
        skeleton: RouteSkeleton,
        url: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            label: "fly-view",
            skeleton,
            url: Arc::new(url),
        }
    }

    pub fn edit(
        skeleton: RouteSkeleton,
        url: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            label: "fly-edit",
            skeleton,
            url: Arc::new(url),
        }
    }

    pub(super) fn link(&self, id: &str) -> Option<Link> {
        let url = (self.url)(id)?;
        Some(
            Link::make(crate::fly::i18n::msg(self.label), url)
                .skeleton(self.skeleton.clone())
                .subtle()
                .color(Color::Gray),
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
                    ctx,
                ) {
                    ResolvedControl::Action(action) => action.render_schema(ctx, sink),
                    ResolvedControl::Popconfirm(pop) => pop.render_schema(ctx, sink),
                }
            }
        }
    }

    /// 「More」里的排序键：普通 0、橙色 1、红色 2。
    pub(super) fn tone(&self, ctx: &ClosureCtx<'_>) -> u8 {
        let color = match self {
            Self::Link(link) if link.is_danger(ctx) => Color::Danger,
            Self::Link(_) => Color::Gray,
            Self::Action(action) => action.chrome().color.get(ctx),
            Self::Popconfirm(pop) => pop.chrome.color.get(ctx),
            Self::Toggle(toggle, ..) => toggle.resolve_toggle(ctx).color,
        };
        match color {
            Color::Warning => 1,
            Color::Danger => 2,
            _ => 0,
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
    default_placement: OverlayPlacement,
) -> RowControl {
    if let Some(toggle) = &action.toggle {
        let mut toggle = toggle.clone().row_bound(key.clone(), arguments.clone());
        *toggle.chrome_mut() = action.resolved_chrome(toggle.chrome().clone());
        return RowControl::Toggle(Box::new(toggle), method, key, arguments);
    }
    if let Some(pop_cfg) = &action.popconfirm {
        let chrome = action.resolved_chrome(action.action.chrome().clone());
        let pop = pop_cfg
            .build(method, chrome, default_placement)
            .row_bound(key, arguments);
        return RowControl::Popconfirm(Box::new(pop));
    }
    if let Some(custom) = &action.custom_popconfirm {
        let mut pop = custom.clone().row_bound(key, arguments);
        pop.chrome = if action.chrome_configured {
            action.resolved_chrome(action.action.chrome().clone())
        } else {
            action.resolved_chrome(pop.chrome)
        };
        return RowControl::Popconfirm(Box::new(pop));
    }
    let mut act = action
        .action
        .clone()
        .action(method)
        .key(key)
        .arguments(arguments)
        .with_local_choices();
    if action.has_preview() {
        act = act.map_modal(|modal| action.apply_preview_to_modal(modal));
    }
    *act.chrome_mut() = action.resolved_chrome(act.chrome().clone());
    RowControl::Action(Box::new(act))
}

pub(super) fn resolve_toggle_control(
    toggle: &ToggleAction,
    method: String,
    key: String,
    arguments: Vec<Value>,
    placement: OverlayPlacement,
    ctx: &ClosureCtx<'_>,
) -> ResolvedControl {
    let res = toggle.resolve_toggle(ctx);
    let mut chrome = toggle.chrome().clone();
    chrome.label = Closure::value(res.label);
    chrome.color = Closure::value(res.color);
    if let Some(title) = res.confirm_title {
        if !res.use_modal {
            let mut pop = Popconfirm::make(method)
                .title(title)
                .confirm_color(res.confirm_color)
                .placement(res.popconfirm_placement.unwrap_or(placement))
                .row_bound(key, arguments);
            pop.chrome = chrome;
            if let Some(desc) = res.confirm_description {
                pop = pop.description(desc);
            }
            if let Some(label) = res.confirm_label {
                pop = pop.confirm_label(label);
            }
            if let Some(label) = res.cancel_label {
                pop = pop.cancel_label(label);
            }
            return ResolvedControl::Popconfirm(Box::new(pop));
        }
        let mut modal = Modal::make(title).color(res.confirm_color);
        if let Some(desc) = res.confirm_description {
            modal = modal.description(desc);
        }
        if let Some(label) = res.confirm_label {
            modal = modal.submit_label(label);
        }
        if let Some(label) = res.cancel_label {
            modal = modal.cancel_label(label);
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

/// 不设 size：触发按钮取所在位置的默认档，菜单项与页头「更多」同为 md 档。
pub(super) fn more(id: &str, prefix: &str) -> Menu {
    // 描边的 default 变体：与平铺的 subtle 文字键区分开，一眼看出这是下拉而不是又一个动作。
    Menu::make(crate::fly::i18n::msg("fly-more"))
        .key(format!("{prefix}-{id}"))
        .class("kxed-row-more")
        .variant_default()
        .icon(crate::sdui::icons::chevron_down())
        .icon_after()
}

/// 行内删除的触发按钮用 subtle 红色，破坏性动作一眼可辨，实心红只留给确认弹窗里的确认键。
pub(super) fn row_delete(delete: &RowDelete, id: &str, suffix: &str) -> Action {
    delete_confirm_as(
        delete.method.clone(),
        delete.label.clone(),
        delete.recoverable,
    )
    .color(Color::Danger)
    .subtle()
    .key(format!("{}:{id}{suffix}", delete.method))
    .arguments([Value::String(id.to_string())])
}
