use super::row_control::{resolve_toggle_control, ResolvedControl};
use super::ResourceAction;
use crate::sdui::{
    Action, ActionChrome, ClosureCtx, Color, MenuItem, OverlayPlacement, Popconfirm,
    PositionDefault, RenderSink, SchemaComponent, Size, ToggleAction, Variant,
};
use serde_json::Value;
use std::sync::Arc;

pub(super) enum HeaderControl {
    Action(Box<Action>),
    Popconfirm(Box<Popconfirm>, Option<Arc<Value>>),
    Toggle(
        Box<ToggleAction>,
        String,
        String,
        Vec<Value>,
        Option<Arc<Value>>,
    ),
}

impl HeaderControl {
    pub(super) fn chrome(&self) -> &ActionChrome {
        match self {
            Self::Action(action) => action.chrome(),
            Self::Popconfirm(pop, _) => &pop.chrome,
            Self::Toggle(toggle, ..) => toggle.chrome(),
        }
    }

    pub(super) fn is_danger(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.chrome().color.get(ctx) == Color::Danger
    }

    pub(super) fn into_menu_item(self, ctx: &ClosureCtx<'_>) -> MenuItem {
        match self {
            Self::Action(action) => MenuItem::action(*action),
            Self::Popconfirm(pop, _) => {
                MenuItem::popconfirm(pop.placement(OverlayPlacement::Start))
            }
            Self::Toggle(toggle, method, key, args, record) => {
                let bound_ctx;
                let eval_ctx = match &record {
                    Some(rec) => {
                        bound_ctx = ctx.with_record(rec);
                        &bound_ctx
                    }
                    None => ctx,
                };
                match resolve_toggle_control(
                    &toggle,
                    method,
                    key,
                    args,
                    OverlayPlacement::Start,
                    false,
                    eval_ctx,
                ) {
                    ResolvedControl::Action(action) => MenuItem::action(*action),
                    ResolvedControl::Popconfirm(pop) => MenuItem::popconfirm(*pop),
                }
            }
        }
    }
}

impl SchemaComponent for HeaderControl {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        match self {
            Self::Action(action) => action.render_schema(ctx, sink),
            Self::Popconfirm(pop, Some(record)) => {
                let bound = ctx.with_record(record);
                pop.render_schema(&bound, sink);
            }
            Self::Popconfirm(pop, None) => pop.render_schema(ctx, sink),
            Self::Toggle(toggle, method, key, args, record) => {
                let bound_ctx;
                let eval_ctx = match record {
                    Some(rec) => {
                        bound_ctx = ctx.with_record(rec);
                        &bound_ctx
                    }
                    None => ctx,
                };
                if toggle.name_with(eval_ctx) == *method {
                    toggle.render_schema(eval_ctx, sink);
                    return;
                }
                match resolve_toggle_control(
                    toggle,
                    method.clone(),
                    key.clone(),
                    args.clone(),
                    OverlayPlacement::Bottom,
                    false,
                    eval_ctx,
                ) {
                    ResolvedControl::Action(action) => action.render_schema(eval_ctx, sink),
                    ResolvedControl::Popconfirm(pop) => pop.render_schema(eval_ctx, sink),
                }
            }
        }
    }
}

pub(super) struct WithRecord<T> {
    pub inner: T,
    pub record: Arc<Value>,
}

impl<T: SchemaComponent> SchemaComponent for WithRecord<T> {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let bound = ctx.with_record(&self.record);
        self.inner.render_schema(&bound, sink);
    }
}

/// 页头动作区的位置默认：没写变体的资源动作画成中性 default 按钮，页头因此只有页面主入口是实心主色。
/// Default 变体不显示颜色，只写了颜色的动作在页头是中性按钮；要在页头显示颜色就显式写变体。
const HEADER_DEFAULT: PositionDefault = PositionDefault {
    variant: Variant::Default,
    size: Size::Md,
};

fn header_chrome(action: &ResourceAction, base: ActionChrome) -> ActionChrome {
    let mut chrome = action.resolved_chrome(base);
    chrome.position_default = HEADER_DEFAULT;
    chrome
}

pub(super) fn build_header_control(
    action: &ResourceAction,
    method: String,
    key: String,
    arguments: Vec<Value>,
    record: Option<Arc<Value>>,
) -> HeaderControl {
    if let Some(toggle) = &action.toggle {
        let mut toggle = toggle.clone().row_bound(key.clone(), arguments.clone());
        *toggle.chrome_mut() = header_chrome(action, toggle.chrome().clone());
        if let Some(rec) = &record {
            toggle = toggle.with_record(rec.clone());
        }
        return HeaderControl::Toggle(Box::new(toggle), method, key, arguments, record);
    }
    if let Some(pop_cfg) = &action.popconfirm {
        let chrome = header_chrome(action, action.action.chrome().clone());
        let pop = pop_cfg
            .build(method, chrome, OverlayPlacement::Bottom)
            .row_bound(key, arguments);
        return HeaderControl::Popconfirm(Box::new(pop), record);
    }
    if let Some(custom) = &action.custom_popconfirm {
        let mut pop = custom.clone().row_bound(key, arguments);
        pop.chrome = if action.chrome_configured {
            header_chrome(action, action.action.chrome().clone())
        } else {
            header_chrome(action, pop.chrome)
        };
        return HeaderControl::Popconfirm(Box::new(pop), record);
    }
    let mut act = action
        .action
        .clone()
        .action(method)
        .key(key)
        .arguments(arguments);
    *act.chrome_mut() = header_chrome(action, act.chrome().clone());
    if let Some(rec) = &record {
        act = act.with_record(rec.clone());
    }
    HeaderControl::Action(Box::new(act))
}
