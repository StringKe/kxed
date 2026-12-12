use super::events::tpl_has_dispatch_target;
use super::{generate_component_call, generate_local_view_with_core};
use crate::ir::IrNode;
use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;

pub(super) fn slot_fn_ident(slot_id: u32) -> Ident {
    Ident::new(&format!("__kx_slot_{slot_id}"), Span::call_site())
}

pub(super) fn collect_render_ops(nodes: &[IrNode], core: &TokenStream, out: &mut Vec<TokenStream>) {
    for node in nodes {
        match node {
            IrNode::StaticChunk(idx) => {
                out.push(quote! { #core::block::SnapshotRenderOp::Static(#idx) });
            }
            IrNode::RcdataScope(children) => {
                out.push(quote! { #core::block::SnapshotRenderOp::EnterRcdata });
                collect_render_ops(children, core, out);
                out.push(quote! { #core::block::SnapshotRenderOp::ExitRcdata });
            }
            IrNode::AttrAnchor { slots } => {
                let attr_str = format!(" data-kx-s=\"{slots}\"");
                out.push(quote! { #core::block::SnapshotRenderOp::AttrAnchor(#attr_str) });
            }
            IrNode::EventAttr {
                event_name,
                handler_id,
            } => {
                out.push(quote! {
                    #core::block::SnapshotRenderOp::EventAttr {
                        event_name: #event_name,
                        handler_id: #handler_id,
                    }
                });
            }
            IrNode::DynamicText {
                slot_id,
                emit_anchors,
                ..
            }
            | IrNode::Conditional {
                slot_id,
                emit_anchors,
                ..
            }
            | IrNode::Match {
                slot_id,
                emit_anchors,
                ..
            }
            | IrNode::KeyedFor {
                slot_id,
                emit_anchors,
                ..
            }
            | IrNode::Component {
                slot_id,
                emit_anchors,
                ..
            } => {
                out.push(quote! {
                    #core::block::SnapshotRenderOp::Slot {
                        slot_id: #slot_id,
                        emit_anchors: #emit_anchors,
                    }
                });
            }
            IrNode::DynamicAttr { slot_id, .. }
            | IrNode::DynamicBoolAttr { slot_id, .. }
            | IrNode::AttrSpread { slot_id, .. } => {
                out.push(quote! {
                    #core::block::SnapshotRenderOp::Slot {
                        slot_id: #slot_id,
                        emit_anchors: false,
                    }
                });
            }
        }
    }
}

pub(super) fn collect_child_slot_helpers(
    nodes: &[IrNode],
    core: &TokenStream,
    out: &mut Vec<TokenStream>,
) {
    for node in nodes {
        match node {
            IrNode::RcdataScope(children) => {
                collect_child_slot_helpers(children, core, out);
            }
            IrNode::Conditional {
                slot_id,
                cond,
                then_tpl,
                else_tpl,
                ..
            } => {
                let fn_ident = slot_fn_ident(*slot_id);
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
                out.push(quote! {
                    let #fn_ident = |__kx_op: #core::render::SlotOp<'_, '_>| {
                        if #cond {
                            let __kx_v = #then_view;
                            #core::render::apply_branch_op(&__kx_v, #slot_id, 2u32, #then_has_events, __kx_op);
                        } else {
                            #else_arm
                        }
                    };
                });
            }
            IrNode::Match {
                slot_id,
                scrutinee,
                arms,
                ..
            } => {
                let fn_ident = slot_fn_ident(*slot_id);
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
                out.push(quote! {
                    let #fn_ident = |__kx_op: #core::render::SlotOp<'_, '_>| {
                        match #scrutinee {
                            #(#match_arms)*
                        }
                    };
                });
            }
            IrNode::KeyedFor {
                slot_id,
                pat,
                iter,
                key_expr,
                body_tpl,
                emit_anchors,
            } => {
                let fn_ident = slot_fn_ident(*slot_id);
                let body_has_events = tpl_has_dispatch_target(body_tpl);
                let body_view = generate_local_view_with_core(body_tpl, core);
                out.push(quote! {
                    let #fn_ident = |__kx_op: #core::render::SlotOp<'_, '_>| {
                        let __kx_iter = ::core::iter::IntoIterator::into_iter(#iter);
                        let mut __kx_list_state = #core::render::KeyedSlotState::new(
                            __kx_op,
                            ::core::iter::Iterator::size_hint(&__kx_iter).0,
                            #slot_id,
                            #emit_anchors,
                            #body_has_events,
                        );
                        for #pat in __kx_iter {
                            let __kx_key_ref = &(#key_expr);
                            let __kx_item = #body_view;
                            __kx_list_state.visit(__kx_key_ref, &__kx_item);
                        }
                        __kx_list_state.finish();
                    };
                });
            }
            IrNode::Component {
                slot_id,
                path,
                props,
                slots,
                children,
                ..
            } => {
                let fn_ident = slot_fn_ident(*slot_id);
                let call = generate_component_call(path, props, slots, children.as_deref(), core);
                out.push(quote! {
                    let #fn_ident = |__kx_op: #core::render::SlotOp<'_, '_>| {
                        let __kx_comp = #call;
                        #core::render::apply_component_op(&__kx_comp, #slot_id, __kx_op);
                    };
                });
            }
            _ => {}
        }
    }
}

pub(super) fn collect_slot_stmts(
    nodes: &[IrNode],
    core: &TokenStream,
    snap_stmts: &mut Vec<TokenStream>,
    eval_slot_arms: &mut Vec<TokenStream>,
) {
    for node in nodes {
        match node {
            IrNode::StaticChunk(_) | IrNode::AttrAnchor { .. } | IrNode::EventAttr { .. } => {}
            IrNode::RcdataScope(children) => {
                collect_slot_stmts(children, core, snap_stmts, eval_slot_arms);
            }
            IrNode::DynamicText {
                slot_id,
                expr,
                rcdata_raw,
                ..
            } => {
                let val_expr = if *rcdata_raw {
                    quote! {
                        #core::render::render_rcdata_slot(&(#expr))
                    }
                } else {
                    quote! {
                        #core::render::RenderSsr::to_dynamic_slot(&(#expr))
                    }
                };
                snap_stmts.push(quote! { __kx_snap.push_slot(#val_expr); });
                eval_slot_arms.push(quote! {
                    #slot_id => { *__kx_out = ::core::option::Option::Some(#val_expr); }
                });
            }
            IrNode::DynamicAttr {
                slot_id,
                name,
                expr,
                rcdata_raw,
            } => {
                let val_expr = if *rcdata_raw {
                    let prefix = format!(" {name}=\"");
                    quote! {
                        #core::render::render_rcdata_attr_slot(&(#expr), #prefix)
                    }
                } else {
                    quote! {
                        #core::render::IntoOptionalAttr::to_attr_slot(&(#expr), #name)
                    }
                };
                snap_stmts.push(quote! { __kx_snap.push_slot(#val_expr); });
                eval_slot_arms.push(quote! {
                    #slot_id => { *__kx_out = ::core::option::Option::Some(#val_expr); }
                });
            }
            IrNode::DynamicBoolAttr {
                slot_id,
                name,
                expr,
                rcdata_raw,
            } => {
                let val_expr = if *rcdata_raw {
                    let prefix = format!(" {name}");
                    quote! {
                        #core::block::DynamicSlot::RawHtml(if #expr {
                            ::std::string::String::from(#prefix)
                        } else {
                            ::std::string::String::new()
                        })
                    }
                } else {
                    quote! {
                        #core::block::DynamicSlot::BoolAttr {
                            name: #core::buffer::AttrStr::from_static(#name),
                            enabled: (#expr),
                        }
                    }
                };
                snap_stmts.push(quote! { __kx_snap.push_slot(#val_expr); });
                eval_slot_arms.push(quote! {
                    #slot_id => { *__kx_out = ::core::option::Option::Some(#val_expr); }
                });
            }
            IrNode::AttrSpread {
                slot_id,
                expr,
                rcdata_raw,
            } => {
                let val_expr = if *rcdata_raw {
                    quote! {
                        #core::render::render_rcdata_spread_slot(&(#expr))
                    }
                } else {
                    quote! {
                        #core::block::DynamicSlot::Spread(
                            #core::render::RenderAttrs::to_attr_bag(&(#expr))
                        )
                    }
                };
                snap_stmts.push(quote! { __kx_snap.push_slot(#val_expr); });
                eval_slot_arms.push(quote! {
                    #slot_id => { *__kx_out = ::core::option::Option::Some(#val_expr); }
                });
            }
            IrNode::Conditional { slot_id, .. }
            | IrNode::Match { slot_id, .. }
            | IrNode::KeyedFor { slot_id, .. }
            | IrNode::Component { slot_id, .. } => {
                let fn_ident = slot_fn_ident(*slot_id);
                snap_stmts.push(quote! {
                    #fn_ident(#core::render::SlotOp::Snapshot(__kx_snap));
                });
                eval_slot_arms.push(quote! {
                    #slot_id => {
                        #fn_ident(#core::render::SlotOp::EvalSlot(__kx_out));
                    }
                });
            }
        }
    }
}
