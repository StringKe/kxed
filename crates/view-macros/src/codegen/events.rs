use super::slots::slot_fn_ident;
use crate::ir::{IrNode, IrTemplate};
use proc_macro2::TokenStream;
use quote::quote;

fn nodes_have_dispatch_target(nodes: &[IrNode]) -> bool {
    nodes.iter().any(|node| match node {
        IrNode::RcdataScope(children) => nodes_have_dispatch_target(children),
        IrNode::DynamicText { .. } => true,
        IrNode::Conditional {
            then_tpl, else_tpl, ..
        } => {
            tpl_has_dispatch_target(then_tpl)
                || else_tpl.as_deref().is_some_and(tpl_has_dispatch_target)
        }
        IrNode::Match { arms, .. } => arms.iter().any(|a| tpl_has_dispatch_target(&a.body_tpl)),
        IrNode::KeyedFor { body_tpl, .. } => tpl_has_dispatch_target(body_tpl),
        IrNode::Component { .. } => true,
        _ => false,
    })
}

pub(super) fn tpl_has_dispatch_target(tpl: &IrTemplate) -> bool {
    !tpl.events.is_empty() || nodes_have_dispatch_target(&tpl.nodes)
}

pub(super) struct NestedEventStmts {
    pub count: Vec<TokenStream>,
    pub dispatch: Vec<TokenStream>,
    pub count_by_path: Vec<TokenStream>,
    pub path: Vec<TokenStream>,
}

pub(super) fn collect_nested_event_stmts(
    nodes: &[IrNode],
    core: &TokenStream,
    out: &mut NestedEventStmts,
) {
    for node in nodes {
        match node {
            IrNode::RcdataScope(children) => {
                collect_nested_event_stmts(children, core, out);
            }
            IrNode::DynamicText { slot_id, expr, .. } => {
                out.count_by_path.push(quote! {
                    if *__kx_matches <= 1
                        && __kx_target_segments.get(__kx_depth)
                            == ::core::option::Option::Some(&#core::render::EventPathSegment::Dynamic { slot_id: #slot_id })
                    {
                        #core::render::RenderSsr::count_event_matches_by_path(
                            &(#expr),
                            __kx_target_segments,
                            __kx_depth + 1,
                            __kx_target_local_id,
                            __kx_matches,
                        );
                    }
                });
                out.path.push(quote! {
                    if !*__kx_dispatched
                        && __kx_target_segments.get(__kx_depth)
                            == ::core::option::Option::Some(&#core::render::EventPathSegment::Dynamic { slot_id: #slot_id })
                    {
                        #core::render::RenderSsr::dispatch_event_by_path(
                            &(#expr),
                            __kx_target_segments,
                            __kx_depth + 1,
                            __kx_target_local_id,
                            __kx_event,
                            __kx_dispatched,
                        );
                    }
                });
            }
            IrNode::Conditional {
                slot_id,
                then_tpl,
                else_tpl,
                ..
            } => {
                if tpl_has_dispatch_target(then_tpl)
                    || else_tpl.as_deref().is_some_and(tpl_has_dispatch_target)
                {
                    push_nested_slot_event_calls(*slot_id, core, out);
                }
            }
            IrNode::Match { slot_id, arms, .. } => {
                if arms.iter().any(|a| tpl_has_dispatch_target(&a.body_tpl)) {
                    push_nested_slot_event_calls(*slot_id, core, out);
                }
            }
            IrNode::KeyedFor {
                slot_id, body_tpl, ..
            } => {
                if tpl_has_dispatch_target(body_tpl) {
                    push_nested_slot_event_calls(*slot_id, core, out);
                }
            }
            IrNode::Component { slot_id, .. } => {
                push_nested_slot_event_calls(*slot_id, core, out);
            }
            _ => {}
        }
    }
}

fn push_nested_slot_event_calls(
    slot_id: u32,
    core: &TokenStream,
    out: &mut NestedEventStmts,
) {
    let fn_ident = slot_fn_ident(slot_id);
    out.count.push(quote! {
        if *__kx_matches <= 1 {
            #fn_ident(#core::render::SlotOp::CountEventMatches {
                handler_id: __kx_handler_id,
                scope: __kx_scope,
                matches: __kx_matches,
            });
        }
    });
    out.dispatch.push(quote! {
        if !*__kx_dispatched {
            #fn_ident(#core::render::SlotOp::DispatchEvent {
                handler_id: __kx_handler_id,
                event: __kx_event,
                scope: __kx_scope,
                dispatched: __kx_dispatched,
            });
        }
    });
    out.count_by_path.push(quote! {
        if *__kx_matches <= 1 {
            #fn_ident(#core::render::SlotOp::CountByPath {
                target_segments: __kx_target_segments,
                depth: __kx_depth,
                target_local_id: __kx_target_local_id,
                matches: __kx_matches,
            });
        }
    });
    out.path.push(quote! {
        if !*__kx_dispatched {
            #fn_ident(#core::render::SlotOp::DispatchByPath {
                target_segments: __kx_target_segments,
                depth: __kx_depth,
                target_local_id: __kx_target_local_id,
                event: __kx_event,
                dispatched: __kx_dispatched,
            });
        }
    });
}
