use super::events::tpl_has_dispatch_target;
use super::slots::slot_fn_ident;
use super::{generate_component_call, generate_local_view_with_core};
use crate::ir::IrNode;
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Expr, Pat, Type};

pub(super) fn nodes_have_let(nodes: &[IrNode]) -> bool {
    nodes.iter().any(|node| match node {
        IrNode::Let { .. } => true,
        IrNode::Scope(children) | IrNode::RcdataScope(children) => nodes_have_let(children),
        _ => false,
    })
}

pub(super) fn generate_let_stmt(pat: &Pat, ty: Option<&Type>, expr: &Expr) -> TokenStream {
    let ty_tokens = ty.map(|t| quote! { : #t });
    quote! {
        #[allow(unused_variables)]
        let #pat #ty_tokens = #expr;
    }
}

pub(super) fn generate_slot_closure(node: &IrNode, core: &TokenStream) -> Option<TokenStream> {
    match node {
        IrNode::Conditional {
            slot_id,
            cond,
            then_tpl,
            else_tpl,
            ..
        } => {
            let then_has_events = tpl_has_dispatch_target(then_tpl);
            let then_view = generate_local_view_with_core(then_tpl, core);
            let else_arm = match else_tpl {
                Some(et) => {
                    let else_has_events = tpl_has_dispatch_target(et);
                    let else_view = generate_local_view_with_core(et, core);
                    quote! {
                        let __kx_v = #else_view;
                        #core::render::apply_branch_op(&__kx_v, #slot_id, 1u32, #else_has_events, __kx_op);
                    }
                }
                None => quote! {
                    #core::render::apply_empty_branch_op(__kx_op);
                },
            };
            Some(quote! {
                |__kx_op: #core::render::SlotOp<'_, '_>| {
                    if #cond {
                        let __kx_v = #then_view;
                        #core::render::apply_branch_op(&__kx_v, #slot_id, 2u32, #then_has_events, __kx_op);
                    } else {
                        #else_arm
                    }
                }
            })
        }
        IrNode::Match {
            slot_id,
            scrutinee,
            arms,
            ..
        } => {
            let match_arms = arms.iter().map(|arm| {
                let pat = &arm.pat;
                let guard = arm.guard.as_ref().map(|g| quote! { if #g });
                let branch_id = arm.branch_id;
                let arm_has_events = tpl_has_dispatch_target(&arm.body_tpl);
                let body_view = generate_local_view_with_core(&arm.body_tpl, core);
                quote! {
                    #pat #guard => {
                        let __kx_v = #body_view;
                        #core::render::apply_branch_op(&__kx_v, #slot_id, #branch_id, #arm_has_events, __kx_op);
                    }
                }
            });
            Some(quote! {
                |__kx_op: #core::render::SlotOp<'_, '_>| {
                    match #scrutinee {
                        #(#match_arms)*
                    }
                }
            })
        }
        IrNode::KeyedFor {
            slot_id,
            pat,
            iter,
            key_expr,
            body_tpl,
            emit_anchors,
        } => {
            let body_has_events = tpl_has_dispatch_target(body_tpl);
            let body_view = generate_local_view_with_core(body_tpl, core);
            let loop_body = match key_expr {
                Some(key_expr) => quote! {
                    for #pat in __kx_iter {
                        let __kx_key_ref = &(#key_expr);
                        let __kx_item = #body_view;
                        __kx_list_state.visit(__kx_key_ref, &__kx_item);
                    }
                },
                None => quote! {
                    for (__kx_idx, #pat) in ::core::iter::Iterator::enumerate(__kx_iter) {
                        let __kx_key_ref = &(__kx_idx as u64);
                        let __kx_item = #body_view;
                        __kx_list_state.visit(__kx_key_ref, &__kx_item);
                    }
                },
            };
            Some(quote! {
                |__kx_op: #core::render::SlotOp<'_, '_>| {
                    let __kx_iter = ::core::iter::IntoIterator::into_iter(#iter);
                    let mut __kx_list_state = #core::render::KeyedSlotState::new(
                        __kx_op,
                        ::core::iter::Iterator::size_hint(&__kx_iter).0,
                        #slot_id,
                        #emit_anchors,
                        #body_has_events,
                    );
                    #loop_body
                    __kx_list_state.finish();
                }
            })
        }
        IrNode::Component {
            slot_id,
            path,
            props,
            slots,
            children,
            ..
        } => {
            let call = generate_component_call(path, props, slots, children.as_deref(), core);
            Some(quote! {
                |__kx_op: #core::render::SlotOp<'_, '_>| {
                    let __kx_comp = #call;
                    #core::render::apply_component_op(&__kx_comp, #slot_id, __kx_op);
                }
            })
        }
        _ => None,
    }
}

pub(super) fn generate_slot_call(
    node: &IrNode,
    slot_id: u32,
    op: TokenStream,
    inline: bool,
    core: &TokenStream,
) -> TokenStream {
    if inline {
        let closure = generate_slot_closure(node, core)
            .expect("generate_slot_call only called for composite slot nodes");
        quote! {
            (#closure)(#op);
        }
    } else {
        let fn_ident = slot_fn_ident(slot_id);
        quote! {
            #fn_ident(#op);
        }
    }
}
