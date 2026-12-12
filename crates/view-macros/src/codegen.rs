use proc_macro2::{Ident, Span, TokenStream};
use proc_macro_crate::{crate_name, FoundCrate};
use quote::quote;
use syn::ExprPath;

use crate::ir::{AttrCheck, IrNode, IrTemplate};

/// Resolves the path to `kxed_view_core` (works whether the caller depends on
/// `kxed-view-core` directly or via the `kxed-view` / `kxed` facade).
fn core_crate_path() -> TokenStream {
    if let Ok(found) = crate_name("kxed-view-core") {
        match found {
            FoundCrate::Itself => quote!(crate),
            FoundCrate::Name(name) => {
                let ident = Ident::new(&name, Span::call_site());
                quote!(::#ident)
            }
        }
    } else if let Ok(found) = crate_name("kxed-view") {
        match found {
            FoundCrate::Itself => quote!(crate),
            FoundCrate::Name(name) => {
                let ident = Ident::new(&name, Span::call_site());
                quote!(::#ident)
            }
        }
    } else {
        quote!(::kxed_view_core)
    }
}

pub fn generate_view(tpl: &IrTemplate) -> TokenStream {
    let core = core_crate_path();
    generate_view_with_core(tpl, &core)
}

pub fn generate_view_with_core(tpl: &IrTemplate, core: &TokenStream) -> TokenStream {
    generate_view_inner(tpl, core, true)
}

fn generate_local_view_with_core(tpl: &IrTemplate, core: &TokenStream) -> TokenStream {
    generate_view_inner(tpl, core, false)
}

fn generate_view_inner(tpl: &IrTemplate, core: &TokenStream, move_closure: bool) -> TokenStream {
    let checks = generate_attr_checks(&tpl.attr_checks, core);
    let view_expr = generate_template_expr(tpl, core, move_closure);
    quote! {
        {
            #[allow(unused_braces, clippy::needless_update)]
            {
                #checks
                #view_expr
            }
        }
    }
}

fn generate_attr_checks(checks: &[AttrCheck], core: &TokenStream) -> TokenStream {
    if checks.is_empty() {
        return quote! {};
    }
    let stmts = checks.iter().map(|c| {
        let el = Ident::new(c.element_struct, Span::call_site());
        let attr = &c.attr_ident;
        quote! {
            #core::elements::#el.#attr();
        }
    });
    quote! {
        const _: fn() = || {
            use #core::elements::GlobalAttributes as _;
            #(#stmts)*
        };
    }
}

fn props_type_from_path(path: &ExprPath) -> ExprPath {
    let mut out = path.clone();
    if let Some(last) = out.path.segments.last_mut() {
        let name = format!("{}Props", last.ident);
        last.ident = Ident::new(&name, last.ident.span());
    }
    out
}

fn generate_component_call(
    path: &ExprPath,
    props: &[(Ident, syn::Expr)],
    slots: &[(Ident, IrTemplate)],
    children: Option<&IrTemplate>,
    core: &TokenStream,
) -> TokenStream {
    let props_ty = props_type_from_path(path);
    let prop_inits = props.iter().map(|(k, v)| {
        quote! { #k: ::core::convert::Into::into(#v), }
    });
    let slot_inits = slots.iter().map(|(k, tpl)| {
        let sub = generate_view_with_core(tpl, core);
        quote! { #k: ::core::convert::Into::into(::std::boxed::Box::new(#sub) as #core::render::BoxView<'_>), }
    });
    let children_init = children.map(|tpl| {
        let sub = generate_view_with_core(tpl, core);
        quote! { children: ::core::convert::Into::into(::std::boxed::Box::new(#sub) as #core::render::BoxView<'_>), }
    });
    quote! {
        #path(#props_ty {
            #(#prop_inits)*
            #(#slot_inits)*
            #children_init
            ..::core::default::Default::default()
        })
    }
}

fn slot_fn_ident(slot_id: u32) -> Ident {
    Ident::new(&format!("__kx_slot_{slot_id}"), Span::call_site())
}

fn collect_render_ops(nodes: &[IrNode], core: &TokenStream, out: &mut Vec<TokenStream>) {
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

fn collect_child_slot_helpers(nodes: &[IrNode], core: &TokenStream, out: &mut Vec<TokenStream>) {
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
                let then_view = generate_local_view_with_core(then_tpl, core);
                let else_arm = match else_tpl {
                    Some(et) => {
                        let else_view = generate_local_view_with_core(et, core);
                        quote! {
                            let __kx_v = #else_view;
                            #core::render::apply_branch_op(&__kx_v, 1u32, __kx_op);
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
                            #core::render::apply_branch_op(&__kx_v, 2u32, __kx_op);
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
                    let body_view = generate_local_view_with_core(&arm.body_tpl, core);
                    quote! {
                        #pat #guard => {
                            let __kx_v = #body_view;
                            #core::render::apply_branch_op(&__kx_v, #branch_id, __kx_op);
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
                let body_view = generate_local_view_with_core(body_tpl, core);
                out.push(quote! {
                    let #fn_ident = |__kx_op: #core::render::SlotOp<'_, '_>| {
                        let __kx_iter = ::core::iter::IntoIterator::into_iter(#iter);
                        let mut __kx_list_state = #core::render::KeyedSlotState::new(
                            __kx_op,
                            ::core::iter::Iterator::size_hint(&__kx_iter).0,
                            #slot_id,
                        );
                        for #pat in __kx_iter {
                            let __kx_key_ref = &(#key_expr);
                            let __kx_item = #body_view;
                            __kx_list_state.visit(__kx_key_ref, &__kx_item, #emit_anchors);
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

fn generate_ssr_stmt(node: &IrNode, core: &TokenStream) -> TokenStream {
    match node {
        IrNode::StaticChunk(idx) => {
            quote! {
                __kx_sink.buf.push_static(__KX_STATIC_CHUNKS[#idx]);
            }
        }
        IrNode::RcdataScope(children) => {
            let child_stmts: Vec<TokenStream> = children
                .iter()
                .map(|c| generate_ssr_stmt(c, core))
                .collect();
            quote! {
                __kx_sink.with_rcdata(|__kx_sink| {
                    #(#child_stmts)*
                });
            }
        }
        IrNode::DynamicText {
            expr, emit_anchors, ..
        } => {
            if *emit_anchors {
                quote! {
                    __kx_sink.push_anchor("<!--kx:t-->");
                    #core::render::RenderSsr::render_to(&(#expr), __kx_sink);
                    __kx_sink.push_anchor("<!--/kx:t-->");
                }
            } else {
                quote! {
                    #core::render::RenderSsr::render_to(&(#expr), __kx_sink);
                }
            }
        }
        IrNode::DynamicAttr { name, expr, .. } => {
            let prefix = format!(" {name}=\"");
            quote! {
                #core::render::RenderAttrValue::write_attr_to(&(#expr), #prefix, __kx_sink.buf);
            }
        }
        IrNode::DynamicBoolAttr { name, expr, .. } => {
            let prefix = format!(" {name}");
            quote! {
                if #expr {
                    __kx_sink.buf.push_static(#prefix);
                }
            }
        }
        IrNode::AttrSpread { expr, .. } => {
            quote! {
                #core::render::RenderAttrs::write_attrs_to(&(#expr), __kx_sink.buf);
            }
        }
        IrNode::AttrAnchor { slots } => {
            let attr_str = format!(" data-kx-s=\"{slots}\"");
            quote! {
                __kx_sink.push_anchor(#attr_str);
            }
        }
        IrNode::EventAttr {
            event_name,
            handler_id,
        } => {
            let prefix = format!(" data-kx-on-{event_name}=\"");
            quote! {
                __kx_sink.buf.push_static(#prefix);
                __kx_sink.buf.push_u64(::core::primitive::u64::from(
                    __kx_sink.event_scope().handler_id(#handler_id),
                ));
                __kx_sink.buf.push_static("\"");
            }
        }
        IrNode::Conditional {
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
            let fn_ident = slot_fn_ident(*slot_id);
            let call = quote! { #fn_ident(#core::render::SlotOp::Ssr(__kx_sink)); };
            if *emit_anchors {
                let open = format!("<!--kx:b:{slot_id}-->");
                let close = format!("<!--/kx:b:{slot_id}-->");
                quote! {
                    __kx_sink.push_anchor(#open);
                    #call
                    __kx_sink.push_anchor(#close);
                }
            } else {
                call
            }
        }
    }
}

fn collect_slot_stmts(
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
            IrNode::DynamicText { slot_id, expr, .. } => {
                let val_expr = quote! {
                    #core::render::RenderSsr::to_dynamic_slot(&(#expr))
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
            } => {
                let val_expr = quote! {
                    #core::render::IntoOptionalAttr::to_attr_slot(&(#expr), #name)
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
            } => {
                let val_expr = quote! {
                    #core::block::DynamicSlot::BoolAttr {
                        name: #core::buffer::AttrStr::from_static(#name),
                        enabled: (#expr),
                    }
                };
                snap_stmts.push(quote! { __kx_snap.push_slot(#val_expr); });
                eval_slot_arms.push(quote! {
                    #slot_id => { *__kx_out = ::core::option::Option::Some(#val_expr); }
                });
            }
            IrNode::AttrSpread { slot_id, expr } => {
                let val_expr = quote! {
                    #core::block::DynamicSlot::Spread(
                        #core::render::RenderAttrs::to_attr_bag(&(#expr))
                    )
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

fn nodes_have_dispatch_target(nodes: &[IrNode]) -> bool {
    nodes.iter().any(|node| match node {
        IrNode::RcdataScope(children) => nodes_have_dispatch_target(children),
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

fn tpl_has_dispatch_target(tpl: &IrTemplate) -> bool {
    !tpl.events.is_empty() || nodes_have_dispatch_target(&tpl.nodes)
}

fn collect_nested_dispatch_stmts(
    nodes: &[IrNode],
    core: &TokenStream,
    out: &mut Vec<TokenStream>,
) {
    for node in nodes {
        match node {
            IrNode::RcdataScope(children) => {
                collect_nested_dispatch_stmts(children, core, out);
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
                    let fn_ident = slot_fn_ident(*slot_id);
                    out.push(quote! {
                        if !*__kx_dispatched {
                            #fn_ident(#core::render::SlotOp::DispatchEvent {
                                handler_id: __kx_handler_id,
                                event: __kx_event,
                                scope: __kx_scope,
                                dispatched: __kx_dispatched,
                            });
                        }
                    });
                }
            }
            IrNode::Match { slot_id, arms, .. } => {
                if arms.iter().any(|a| tpl_has_dispatch_target(&a.body_tpl)) {
                    let fn_ident = slot_fn_ident(*slot_id);
                    out.push(quote! {
                        if !*__kx_dispatched {
                            #fn_ident(#core::render::SlotOp::DispatchEvent {
                                handler_id: __kx_handler_id,
                                event: __kx_event,
                                scope: __kx_scope,
                                dispatched: __kx_dispatched,
                            });
                        }
                    });
                }
            }
            IrNode::KeyedFor {
                slot_id, body_tpl, ..
            } => {
                if tpl_has_dispatch_target(body_tpl) {
                    let fn_ident = slot_fn_ident(*slot_id);
                    out.push(quote! {
                        if !*__kx_dispatched {
                            #fn_ident(#core::render::SlotOp::DispatchEvent {
                                handler_id: __kx_handler_id,
                                event: __kx_event,
                                scope: __kx_scope,
                                dispatched: __kx_dispatched,
                            });
                        }
                    });
                }
            }
            IrNode::Component { slot_id, .. } => {
                let fn_ident = slot_fn_ident(*slot_id);
                out.push(quote! {
                    if !*__kx_dispatched {
                        #fn_ident(#core::render::SlotOp::DispatchEvent {
                            handler_id: __kx_handler_id,
                            event: __kx_event,
                            scope: __kx_scope,
                            dispatched: __kx_dispatched,
                        });
                    }
                });
            }
            _ => {}
        }
    }
}

fn generate_template_expr(
    tpl: &IrTemplate,
    core: &TokenStream,
    move_closure: bool,
) -> TokenStream {
    let template_id = tpl.template_id;
    let slot_count = tpl.slot_count;
    let static_chunks = &tpl.static_chunks;
    let static_total_len: usize = tpl.static_chunks.iter().map(String::len).sum();
    let reserve_stmt = if static_total_len > 0 {
        quote! { __kx_sink.buf.reserve(#static_total_len); }
    } else {
        quote! {}
    };

    let mut render_ops = Vec::new();
    collect_render_ops(&tpl.nodes, core, &mut render_ops);

    let mut child_slot_helpers = Vec::new();
    collect_child_slot_helpers(&tpl.nodes, core, &mut child_slot_helpers);

    let ssr_stmts: Vec<TokenStream> = tpl
        .nodes
        .iter()
        .map(|node| generate_ssr_stmt(node, core))
        .collect();

    let mut snap_stmts = Vec::new();
    let mut eval_slot_arms = Vec::new();
    collect_slot_stmts(&tpl.nodes, core, &mut snap_stmts, &mut eval_slot_arms);

    let event_checks: Vec<TokenStream> = tpl
        .events
        .iter()
        .map(|ev| {
            let id = ev.handler_id;
            let expr = &ev.expr;
            quote! {
                if !*__kx_dispatched && __kx_scope.handler_id(#id) == __kx_handler_id {
                    *__kx_dispatched = true;
                    #core::render::call_event_handler(&(#expr), __kx_event);
                }
            }
        })
        .collect();

    let mut nested_dispatch_stmts = Vec::new();
    collect_nested_dispatch_stmts(&tpl.nodes, core, &mut nested_dispatch_stmts);

    let closure_kw = if move_closure { quote!(move) } else { quote!() };

    quote! {
        {
            const __KX_STATIC_CHUNKS: &[&str] = &[#(#static_chunks),*];
            const __KX_RENDER_OPS: &[#core::block::SnapshotRenderOp] = &[#(#render_ops),*];
            #core::render::CompiledView::new(
                #core::block::WireTemplateId(#template_id),
                __KX_STATIC_CHUNKS,
                #slot_count,
                #closure_kw |__kx_mode: #core::render::EvalMode<'_, '_>| {
                    #(#child_slot_helpers)*
                    match __kx_mode {
                        #core::render::EvalMode::Ssr(__kx_sink) => {
                            #reserve_stmt
                            #(#ssr_stmts)*
                        }
                        #core::render::EvalMode::Snapshot(__kx_snap) => {
                            #core::render::set_snapshot_layout(
                                __kx_snap,
                                __KX_STATIC_CHUNKS,
                                __KX_RENDER_OPS,
                            );
                            #(#snap_stmts)*
                        }
                        #core::render::EvalMode::EvalSlot {
                            slot_id: __kx_slot_id,
                            out: __kx_out,
                        } => {
                            match __kx_slot_id {
                                #(#eval_slot_arms)*
                                _ => {}
                            }
                        }
                        #core::render::EvalMode::DispatchEvent {
                            handler_id: __kx_handler_id,
                            event: __kx_event,
                            scope: __kx_scope,
                            dispatched: __kx_dispatched,
                        } => {
                            #(#event_checks)*
                            if !*__kx_dispatched {
                                #(#nested_dispatch_stmts)*
                            }
                        }
                    }
                },
            )
        }
    }
}
