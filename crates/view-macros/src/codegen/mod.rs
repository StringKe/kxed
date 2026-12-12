mod events;
mod slots;
mod ssr;

use proc_macro_crate::{FoundCrate, crate_name};
use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;
use syn::ExprPath;

use crate::ir::{AttrCheck, IrTemplate};
use events::{NestedEventStmts, collect_nested_event_stmts};
use slots::{collect_child_slot_helpers, collect_render_ops, collect_slot_stmts, slot_fn_ident};
use ssr::{generate_ssr_stmts_coalesced, nodes_have_ssr_anchors};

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
    } else if let Ok(found) = crate_name("kxed") {
        match found {
            FoundCrate::Itself => quote!(crate::view),
            FoundCrate::Name(name) => {
                let ident = Ident::new(&name, Span::call_site());
                quote!(::#ident::view)
            }
        }
    } else if let Ok(found) = crate_name("kxed-livecell") {
        match found {
            FoundCrate::Itself => quote!(crate::kxed_view),
            FoundCrate::Name(name) => {
                let ident = Ident::new(&name, Span::call_site());
                quote!(::#ident::kxed_view)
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

pub(super) fn generate_local_view_with_core(tpl: &IrTemplate, core: &TokenStream) -> TokenStream {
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

pub(super) fn generate_component_call(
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

fn generate_template_expr(tpl: &IrTemplate, core: &TokenStream, move_closure: bool) -> TokenStream {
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

    let ssr_body = if nodes_have_ssr_anchors(&tpl.nodes) {
        let anchored_stmts = generate_ssr_stmts_coalesced(&tpl.nodes, static_chunks, core, true);
        let clean_stmts = generate_ssr_stmts_coalesced(&tpl.nodes, static_chunks, core, false);
        quote! {
            if __kx_sink.should_emit_anchors() {
                #(#anchored_stmts)*
            } else {
                #(#clean_stmts)*
            }
        }
    } else {
        let clean_stmts = generate_ssr_stmts_coalesced(&tpl.nodes, static_chunks, core, false);
        quote! {
            #(#clean_stmts)*
        }
    };

    let mut snap_stmts = Vec::new();
    let mut eval_slot_arms = Vec::new();
    collect_slot_stmts(&tpl.nodes, core, &mut snap_stmts, &mut eval_slot_arms);

    let count_checks: Vec<TokenStream> = tpl
        .events
        .iter()
        .map(|ev| {
            let id = ev.handler_id;
            quote! {
                if __kx_scope.handler_id(#id) == __kx_handler_id {
                    *__kx_matches = __kx_matches.saturating_add(1);
                }
            }
        })
        .collect();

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

    let count_by_path_checks: Vec<TokenStream> = tpl
        .events
        .iter()
        .map(|ev| {
            let id = ev.handler_id;
            quote! {
                if __kx_depth == __kx_target_segments.len() && __kx_target_local_id == #id {
                    *__kx_matches = __kx_matches.saturating_add(1);
                }
            }
        })
        .collect();

    let path_checks: Vec<TokenStream> = tpl
        .events
        .iter()
        .map(|ev| {
            let id = ev.handler_id;
            let expr = &ev.expr;
            quote! {
                if !*__kx_dispatched && __kx_depth == __kx_target_segments.len() && __kx_target_local_id == #id {
                    *__kx_dispatched = true;
                    #core::render::call_event_handler(&(#expr), __kx_event);
                }
            }
        })
        .collect();

    let mut nested = NestedEventStmts {
        count: Vec::new(),
        dispatch: Vec::new(),
        count_by_path: Vec::new(),
        path: Vec::new(),
    };
    collect_nested_event_stmts(&tpl.nodes, core, &mut nested);
    let NestedEventStmts {
        count: nested_count_stmts,
        dispatch: nested_dispatch_stmts,
        count_by_path: nested_count_by_path_stmts,
        path: nested_path_stmts,
    } = nested;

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
                            #ssr_body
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
                        #core::render::EvalMode::CountEventMatches {
                            handler_id: __kx_handler_id,
                            scope: __kx_scope,
                            matches: __kx_matches,
                            supported: __kx_supported,
                        } => {
                            *__kx_supported = true;
                            #(#count_checks)*
                            if *__kx_matches <= 1 {
                                #(#nested_count_stmts)*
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
                        #core::render::EvalMode::CountByPath {
                            target_segments: __kx_target_segments,
                            depth: __kx_depth,
                            target_local_id: __kx_target_local_id,
                            matches: __kx_matches,
                            supported: __kx_supported,
                        } => {
                            *__kx_supported = true;
                            #(#count_by_path_checks)*
                            if *__kx_matches <= 1 && __kx_depth < __kx_target_segments.len() {
                                #(#nested_count_by_path_stmts)*
                            }
                        }
                        #core::render::EvalMode::DispatchByPath {
                            target_segments: __kx_target_segments,
                            depth: __kx_depth,
                            target_local_id: __kx_target_local_id,
                            event: __kx_event,
                            dispatched: __kx_dispatched,
                        } => {
                            #(#path_checks)*
                            if !*__kx_dispatched && __kx_depth < __kx_target_segments.len() {
                                #(#nested_path_stmts)*
                            }
                        }
                    }
                },
            )
        }
    }
}
