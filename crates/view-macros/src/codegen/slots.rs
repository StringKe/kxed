use super::slot_body::{generate_let_stmt, generate_slot_call, generate_slot_closure};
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
            IrNode::Scope(children) => {
                collect_render_ops(children, core, out);
            }
            IrNode::Let { .. } => {}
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
            IrNode::RcdataScope(children) | IrNode::Scope(children) => {
                collect_child_slot_helpers(children, core, out);
            }
            IrNode::Conditional { slot_id, .. }
            | IrNode::Match { slot_id, .. }
            | IrNode::KeyedFor { slot_id, .. }
            | IrNode::Component { slot_id, .. } => {
                let fn_ident = slot_fn_ident(*slot_id);
                let closure = generate_slot_closure(node, core)
                    .expect("composite slot always produces closure");
                out.push(quote! {
                    let #fn_ident = #closure;
                });
            }
            _ => {}
        }
    }
}

pub(super) fn collect_slot_stmts(
    nodes: &[IrNode],
    core: &TokenStream,
    inline_slots: bool,
    active_lets: &mut Vec<TokenStream>,
    snap_stmts: &mut Vec<TokenStream>,
    eval_slot_arms: &mut Vec<TokenStream>,
) {
    for node in nodes {
        match node {
            IrNode::StaticChunk(_) | IrNode::AttrAnchor { .. } | IrNode::EventAttr { .. } => {}
            IrNode::RcdataScope(children) => {
                collect_slot_stmts(
                    children,
                    core,
                    inline_slots,
                    active_lets,
                    snap_stmts,
                    eval_slot_arms,
                );
            }
            IrNode::Scope(children) => {
                let saved_len = active_lets.len();
                let mut inner_snap = Vec::new();
                collect_slot_stmts(
                    children,
                    core,
                    inline_slots,
                    active_lets,
                    &mut inner_snap,
                    eval_slot_arms,
                );
                active_lets.truncate(saved_len);
                snap_stmts.push(quote! {
                    {
                        #(#inner_snap)*
                    }
                });
            }
            IrNode::Let { pat, ty, expr } => {
                let stmt = generate_let_stmt(pat, ty.as_deref(), expr);
                snap_stmts.push(stmt.clone());
                active_lets.push(stmt);
            }
            IrNode::DynamicText {
                slot_id,
                expr,
                rcdata_raw,
                ..
            } => {
                let val_expr = if *rcdata_raw {
                    quote! { #core::render::render_rcdata_slot(&(#expr)) }
                } else {
                    quote! { #core::render::RenderSsr::to_dynamic_slot(&(#expr)) }
                };
                snap_stmts.push(quote! { __kx_snap.push_slot(#val_expr); });
                eval_slot_arms.push(quote! {
                    #slot_id => {
                        #(#active_lets)*
                        *__kx_out = ::core::option::Option::Some(#val_expr);
                    }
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
                    quote! { #core::render::render_rcdata_attr_slot(&(#expr), #prefix) }
                } else {
                    quote! { #core::render::IntoOptionalAttr::to_attr_slot(&(#expr), #name) }
                };
                snap_stmts.push(quote! { __kx_snap.push_slot(#val_expr); });
                eval_slot_arms.push(quote! {
                    #slot_id => {
                        #(#active_lets)*
                        *__kx_out = ::core::option::Option::Some(#val_expr);
                    }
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
                    #slot_id => {
                        #(#active_lets)*
                        *__kx_out = ::core::option::Option::Some(#val_expr);
                    }
                });
            }
            IrNode::AttrSpread {
                slot_id,
                expr,
                rcdata_raw,
            } => {
                let val_expr = if *rcdata_raw {
                    quote! { #core::render::render_rcdata_spread_slot(&(#expr)) }
                } else {
                    quote! {
                        #core::block::DynamicSlot::Spread(
                            #core::render::RenderAttrs::to_attr_bag(&(#expr))
                        )
                    }
                };
                snap_stmts.push(quote! { __kx_snap.push_slot(#val_expr); });
                eval_slot_arms.push(quote! {
                    #slot_id => {
                        #(#active_lets)*
                        *__kx_out = ::core::option::Option::Some(#val_expr);
                    }
                });
            }
            IrNode::Conditional { slot_id, .. }
            | IrNode::Match { slot_id, .. }
            | IrNode::KeyedFor { slot_id, .. }
            | IrNode::Component { slot_id, .. } => {
                snap_stmts.push(generate_slot_call(
                    node,
                    *slot_id,
                    quote!(#core::render::SlotOp::Snapshot(__kx_snap)),
                    inline_slots,
                    core,
                ));
                let eval_call = generate_slot_call(
                    node,
                    *slot_id,
                    quote!(#core::render::SlotOp::EvalSlot(__kx_out)),
                    inline_slots,
                    core,
                );
                eval_slot_arms.push(quote! {
                    #slot_id => {
                        #(#active_lets)*
                        #eval_call
                    }
                });
            }
        }
    }
}
