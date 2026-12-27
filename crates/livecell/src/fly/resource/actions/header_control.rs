use super::ResourceAction;
use super::row_control::{ResolvedControl, resolve_toggle_control};
use crate::sdui::{
    Action, ActionChrome, ClosureCtx, Color, Link, MenuItem, OverlayPlacement, Popconfirm,
    RenderSink, SchemaComponent, ToggleAction,
};
use serde_json::Value;
use std::sync::Arc;

pub(crate) enum HeaderControl {
    Action(Box<Action>),
    Popconfirm(Box<Popconfirm>, Option<Arc<Value>>),
    Toggle(
        Box<ToggleAction>,
        String,
        String,
        Vec<Value>,
        Option<Arc<Value>>,
    ),
    Link(Box<Link>),
}

impl HeaderControl {
    pub(crate) fn chrome(&self) -> &ActionChrome {
        match self {
            Self::Action(action) => action.chrome(),
            Self::Popconfirm(pop, _) => &pop.chrome,
            Self::Toggle(toggle, ..) => toggle.chrome(),
            Self::Link(link) => link.chrome(),
        }
    }

    pub(crate) fn chrome_mut(&mut self) -> &mut ActionChrome {
        match self {
            Self::Action(action) => action.chrome_mut(),
            Self::Popconfirm(pop, _) => &mut pop.chrome,
            Self::Toggle(toggle, ..) => toggle.chrome_mut(),
            Self::Link(link) => link.chrome_mut(),
        }
    }

    pub(crate) fn is_danger(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.chrome().color.get(ctx) == Color::Danger
    }

    pub(crate) fn into_menu_item(self, ctx: &ClosureCtx<'_>) -> MenuItem {
        match self {
            Self::Action(action) => {
                let record = action.bound_record();
                MenuItem::action(*action).for_record(record)
            }
            Self::Popconfirm(pop, record) => {
                MenuItem::popconfirm(pop.placement(OverlayPlacement::Start)).for_record(record)
            }
            Self::Toggle(toggle, method, key, args, record) => {
                let bound_ctx;
                let eval_ctx = match &record {
                    Some(rec) => {
                        bound_ctx = ctx.for_action_record(rec);
                        &bound_ctx
                    }
                    None => ctx,
                };
                let item = match resolve_toggle_control(
                    &toggle,
                    method,
                    key,
                    args,
                    OverlayPlacement::Start,
                    eval_ctx,
                ) {
                    ResolvedControl::Action(action) => MenuItem::action(*action),
                    ResolvedControl::Popconfirm(pop) => MenuItem::popconfirm(*pop),
                };
                item.for_record(record)
            }
            Self::Link(link) => MenuItem::link(*link),
        }
    }
}

impl SchemaComponent for HeaderControl {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        match self {
            Self::Action(action) => action.render_schema(ctx, sink),
            Self::Popconfirm(pop, Some(record)) => {
                let bound = ctx.for_action_record(record);
                pop.render_schema(&bound, sink);
            }
            Self::Popconfirm(pop, None) => pop.render_schema(ctx, sink),
            Self::Toggle(toggle, method, key, args, record) => {
                let bound_ctx;
                let eval_ctx = match record {
                    Some(rec) => {
                        bound_ctx = ctx.for_action_record(rec);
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
                    eval_ctx,
                ) {
                    ResolvedControl::Action(action) => action.render_schema(eval_ctx, sink),
                    ResolvedControl::Popconfirm(pop) => pop.render_schema(eval_ctx, sink),
                }
            }
            Self::Link(link) => link.render_schema(ctx, sink),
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

pub(crate) fn build_header_control(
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
        .arguments(arguments)
        .with_local_choices();
    if action.has_preview() {
        act = act.map_modal(|modal| action.apply_preview_to_modal(modal));
    }
    *act.chrome_mut() = action.resolved_chrome(act.chrome().clone());
    if let Some(rec) = &record {
        act = act.with_record(rec.clone());
    }
    HeaderControl::Action(Box::new(act))
}
