use super::slot_body::{generate_let_stmt, generate_slot_call};
use crate::ir::{IrEventHandler, IrNode, IrTemplate};
use proc_macro2::TokenStream;
use quote::quote;

fn nodes_have_dispatch_target(nodes: &[IrNode]) -> bool {
    nodes.iter().any(|node| match node {
        IrNode::RcdataScope(children) | IrNode::Scope(children) => {
            nodes_have_dispatch_target(children)
        }
        IrNode::DynamicText { .. } | IrNode::Component { .. } => true,
        IrNode::Conditional {
            then_tpl, else_tpl, ..
        } => {
            tpl_has_dispatch_target(then_tpl)
                || else_tpl.as_deref().is_some_and(tpl_has_dispatch_target)
        }
        IrNode::Match { arms, .. } => arms.iter().any(|a| tpl_has_dispatch_target(&a.body_tpl)),
        IrNode::KeyedFor { body_tpl, .. } => tpl_has_dispatch_target(body_tpl),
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

pub(super) fn collect_event_stmts(
    nodes: &[IrNode],
    events: &[IrEventHandler],
    core: &TokenStream,
    inline_slots: bool,
    out: &mut NestedEventStmts,
) {
    for node in nodes {
        match node {
            IrNode::RcdataScope(children) => {
                collect_event_stmts(children, events, core, inline_slots, out);
            }
            IrNode::Scope(children) => {
                let mut inner = NestedEventStmts {
                    count: Vec::new(),
                    dispatch: Vec::new(),
                    count_by_path: Vec::new(),
                    path: Vec::new(),
                };
                collect_event_stmts(children, events, core, inline_slots, &mut inner);
                if !inner.count.is_empty() {
                    let stmts = inner.count;
                    out.count.push(quote! { { #(#stmts)* } });
                }
                if !inner.dispatch.is_empty() {
                    let stmts = inner.dispatch;
                    out.dispatch.push(quote! { { #(#stmts)* } });
                }
                if !inner.count_by_path.is_empty() {
                    let stmts = inner.count_by_path;
                    out.count_by_path.push(quote! { { #(#stmts)* } });
                }
                if !inner.path.is_empty() {
                    let stmts = inner.path;
                    out.path.push(quote! { { #(#stmts)* } });
                }
            }
            IrNode::Let { pat, ty, expr } => {
                let stmt = generate_let_stmt(pat, ty.as_deref(), expr);
                out.count.push(stmt.clone());
                out.dispatch.push(stmt.clone());
                out.count_by_path.push(stmt.clone());
                out.path.push(stmt);
            }
            IrNode::EventAttr { handler_id, .. } => {
                let id = *handler_id;
                out.count.push(quote! {
                    if __kx_scope.handler_id(#id) == __kx_handler_id {
                        *__kx_matches = __kx_matches.saturating_add(1);
                    }
                });
                out.count_by_path.push(quote! {
                    if __kx_depth == __kx_target_segments.len() && __kx_target_local_id == #id {
                        *__kx_matches = __kx_matches.saturating_add(1);
                    }
                });
                if let Some(ev) = events.iter().find(|e| e.handler_id == id) {
                    let expr = &ev.expr;
                    out.dispatch.push(quote! {
                        if !*__kx_dispatched && __kx_scope.handler_id(#id) == __kx_handler_id {
                            *__kx_dispatched = true;
                            #core::render::call_event_handler(&(#expr), __kx_event);
                        }
                    });
                    out.path.push(quote! {
                        if !*__kx_dispatched
                            && __kx_depth == __kx_target_segments.len()
                            && __kx_target_local_id == #id
                        {
                            *__kx_dispatched = true;
                            #core::render::call_event_handler(&(#expr), __kx_event);
                        }
                    });
                }
            }
            IrNode::DynamicText { slot_id, expr, .. } => {
                out.count_by_path.push(quote! {
                    if *__kx_matches <= 1
                        && __kx_depth < __kx_target_segments.len()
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
                        && __kx_depth < __kx_target_segments.len()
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
                    push_nested_slot_event_calls(node, *slot_id, core, inline_slots, out);
                }
            }
            IrNode::Match { slot_id, arms, .. } => {
                if arms.iter().any(|a| tpl_has_dispatch_target(&a.body_tpl)) {
                    push_nested_slot_event_calls(node, *slot_id, core, inline_slots, out);
                }
            }
            IrNode::KeyedFor {
                slot_id, body_tpl, ..
            } => {
                if tpl_has_dispatch_target(body_tpl) {
                    push_nested_slot_event_calls(node, *slot_id, core, inline_slots, out);
                }
            }
            IrNode::Component { slot_id, .. } => {
                push_nested_slot_event_calls(node, *slot_id, core, inline_slots, out);
            }
            _ => {}
        }
    }
}

fn push_nested_slot_event_calls(
    node: &IrNode,
    slot_id: u32,
    core: &TokenStream,
    inline_slots: bool,
    out: &mut NestedEventStmts,
) {
    let count_call = generate_slot_call(
        node,
        slot_id,
        quote!(#core::render::SlotOp::CountEventMatches {
            handler_id: __kx_handler_id,
            scope: __kx_scope,
            matches: __kx_matches,
        }),
        inline_slots,
        core,
    );
    out.count.push(quote! {
        if *__kx_matches <= 1 {
            #count_call
        }
    });
    let dispatch_call = generate_slot_call(
        node,
        slot_id,
        quote!(#core::render::SlotOp::DispatchEvent {
            handler_id: __kx_handler_id,
            event: __kx_event,
            scope: __kx_scope,
            dispatched: __kx_dispatched,
        }),
        inline_slots,
        core,
    );
    out.dispatch.push(quote! {
        if !*__kx_dispatched {
            #dispatch_call
        }
    });
    let count_by_path_call = generate_slot_call(
        node,
        slot_id,
        quote!(#core::render::SlotOp::CountByPath {
            target_segments: __kx_target_segments,
            depth: __kx_depth,
            target_local_id: __kx_target_local_id,
            matches: __kx_matches,
        }),
        inline_slots,
        core,
    );
    out.count_by_path.push(quote! {
        if *__kx_matches <= 1 && __kx_depth < __kx_target_segments.len() {
            #count_by_path_call
        }
    });
    let dispatch_by_path_call = generate_slot_call(
        node,
        slot_id,
        quote!(#core::render::SlotOp::DispatchByPath {
            target_segments: __kx_target_segments,
            depth: __kx_depth,
            target_local_id: __kx_target_local_id,
            event: __kx_event,
            dispatched: __kx_dispatched,
        }),
        inline_slots,
        core,
    );
    out.path.push(quote! {
        if !*__kx_dispatched && __kx_depth < __kx_target_segments.len() {
            #dispatch_by_path_call
        }
    });
}
