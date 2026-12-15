use super::row_control::{resolve_toggle_control, ResolvedControl};
use super::ResourceAction;
use crate::sdui::{
    Action, ActionChrome, Closure, ClosureCtx, Color, MenuItem, OverlayPlacement, Popconfirm,
    RenderSink, SchemaComponent, ToggleAction, Variant,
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

    pub(super) fn chrome_mut(&mut self) -> &mut ActionChrome {
        match self {
            Self::Action(action) => action.chrome_mut(),
            Self::Popconfirm(pop, _) => &mut pop.chrome,
            Self::Toggle(toggle, ..) => toggle.chrome_mut(),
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

pub(super) fn build_header_control(
    action: &ResourceAction,
    method: String,
    key: String,
    arguments: Vec<Value>,
    record: Option<Arc<Value>>,
) -> HeaderControl {
    if let Some(toggle) = &action.toggle {
        let mut toggle = toggle.clone().row_bound(key.clone(), arguments.clone());
        *toggle.chrome_mut() = action.resolved_chrome(toggle.chrome().clone());
        if let Some(rec) = &record {
            toggle = toggle.with_record(rec.clone());
        }
        return HeaderControl::Toggle(Box::new(toggle), method, key, arguments, record);
    }
    if let Some(pop_cfg) = &action.popconfirm {
        let chrome = action.resolved_chrome(action.action.chrome().clone());
        let pop = pop_cfg
            .build(method, chrome, OverlayPlacement::Bottom)
            .outlined()
            .row_bound(key, arguments);
        return HeaderControl::Popconfirm(Box::new(pop), record);
    }
    if let Some(custom) = &action.custom_popconfirm {
        let mut pop = custom.clone().row_bound(key, arguments);
        pop.chrome = if action.chrome_configured {
            action.resolved_chrome(action.action.chrome().clone())
        } else {
            action.resolved_chrome(pop.chrome)
        };
        return HeaderControl::Popconfirm(Box::new(pop), record);
    }
    let mut act = action
        .action
        .clone()
        .action(method)
        .key(key)
        .arguments(arguments);
    *act.chrome_mut() = action.resolved_chrome(act.chrome().clone());
    if let Some(rec) = &record {
        act = act.with_record(rec.clone());
    }
    HeaderControl::Action(Box::new(act))
}

/// 保证单页页头至多存在一个实心 `Color::Primary` 主按钮：其余实心 Primary 及非主动作的实心 Warning/Info 统一降为描边样式。
pub(super) fn normalize_header_actions(
    actions: Vec<HeaderControl>,
    has_primary_link: bool,
) -> Vec<HeaderControl> {
    let mut primary_taken = has_primary_link;
    let empty = ClosureCtx::empty();
    actions
        .into_iter()
        .map(|control| {
            let is_solid_primary = control.chrome().color.get(&empty) == Color::Primary
                && control.chrome().variant.get(&empty) == Variant::Filled;
            if primary_taken {
                demote_secondary_primary(control)
            } else if is_solid_primary {
                primary_taken = true;
                control
            } else {
                demote_non_primary_filled(control)
            }
        })
        .collect()
}

fn demote_secondary_primary(mut control: HeaderControl) -> HeaderControl {
    let orig_color = control.chrome().color.clone();
    let orig_variant = control.chrome().variant.clone();
    control.chrome_mut().color = Closure::new({
        let orig_color = orig_color.clone();
        let orig_variant = orig_variant.clone();
        move |ctx| {
            let color = orig_color.get(ctx);
            let variant = orig_variant.get(ctx);
            if color == Color::Primary && variant == Variant::Filled {
                Color::Default
            } else {
                color
            }
        }
    });
    control.chrome_mut().variant = Closure::new(move |ctx| {
        let color = orig_color.get(ctx);
        let variant = orig_variant.get(ctx);
        if variant == Variant::Filled
            && matches!(color, Color::Primary | Color::Warning | Color::Info)
        {
            Variant::Outlined
        } else {
            variant
        }
    });
    control
}

fn demote_non_primary_filled(mut control: HeaderControl) -> HeaderControl {
    let orig_color = control.chrome().color.clone();
    let orig_variant = control.chrome().variant.clone();
    control.chrome_mut().variant = Closure::new(move |ctx| {
        let color = orig_color.get(ctx);
        let variant = orig_variant.get(ctx);
        if variant == Variant::Filled && matches!(color, Color::Warning | Color::Info) {
            Variant::Outlined
        } else {
            variant
        }
    });
    control
}
