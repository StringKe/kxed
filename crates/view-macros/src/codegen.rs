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
    let checks = generate_attr_checks(&tpl.attr_checks, core);
    let view_expr = generate_template_expr(tpl, core);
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

fn generate_slot_value_expr(node: &IrNode, core: &TokenStream) -> Option<(u32, TokenStream)> {
    match node {
        IrNode::StaticChunk(_) => None,
        IrNode::DynamicText { slot_id, expr } => Some((
            *slot_id,
            quote! {
                #core::block::DynamicSlot::Text(
                    #core::render::RenderSsrExt::render_to_string(&(#expr))
                )
            },
        )),
        IrNode::DynamicAttr {
            slot_id,
            name,
            expr,
        } => Some((
            *slot_id,
            quote! {
                #core::block::DynamicSlot::Attr {
                    name: ::std::string::ToString::to_string(#name),
                    value: #core::render::IntoOptionalAttr::into_optional_attr(&(#expr)),
                }
            },
        )),
        IrNode::DynamicBoolAttr {
            slot_id,
            name,
            expr,
        } => Some((
            *slot_id,
            quote! {
                #core::block::DynamicSlot::BoolAttr {
                    name: ::std::string::ToString::to_string(#name),
                    enabled: (#expr),
                }
            },
        )),
        IrNode::AttrSpread { slot_id, expr } => Some((
            *slot_id,
            quote! {
                #core::block::DynamicSlot::Spread(
                    #core::render::RenderAttrs::to_attr_bag(&(#expr))
                )
            },
        )),
        IrNode::Conditional {
            slot_id,
            cond,
            then_tpl,
            else_tpl,
        } => {
            let then_view = generate_view_with_core(then_tpl, core);
            let else_arm = match else_tpl {
                Some(et) => {
                    let else_view = generate_view_with_core(et, core);
                    quote! {
                        let __kx_v = #else_view;
                        #core::block::DynamicSlot::Branch {
                            branch_id: 1u32,
                            html: #core::render::RenderSsrExt::render_to_string(&__kx_v),
                            inner: ::core::option::Option::Some(::std::boxed::Box::new(
                                #core::render::View::snapshot(&__kx_v),
                            )),
                        }
                    }
                }
                None => quote! {
                    #core::block::DynamicSlot::Branch {
                        branch_id: 0u32,
                        html: ::std::string::String::new(),
                        inner: ::core::option::Option::None,
                    }
                },
            };
            Some((
                *slot_id,
                quote! {
                    if #cond {
                        let __kx_v = #then_view;
                        #core::block::DynamicSlot::Branch {
                            branch_id: 2u32,
                            html: #core::render::RenderSsrExt::render_to_string(&__kx_v),
                            inner: ::core::option::Option::Some(::std::boxed::Box::new(
                                #core::render::View::snapshot(&__kx_v),
                            )),
                        }
                    } else {
                        #else_arm
                    }
                },
            ))
        }
        IrNode::Match {
            slot_id,
            scrutinee,
            arms,
        } => {
            let match_arms = arms.iter().map(|arm| {
                let pat = &arm.pat;
                let guard = arm.guard.as_ref().map(|g| quote! { if #g });
                let branch_id = arm.branch_id;
                let body_view = generate_view_with_core(&arm.body_tpl, core);
                quote! {
                    #pat #guard => {
                        let __kx_v = #body_view;
                        #core::block::DynamicSlot::Branch {
                            branch_id: #branch_id,
                            html: #core::render::RenderSsrExt::render_to_string(&__kx_v),
                            inner: ::core::option::Option::Some(::std::boxed::Box::new(
                                #core::render::View::snapshot(&__kx_v),
                            )),
                        }
                    }
                }
            });
            Some((
                *slot_id,
                quote! {
                    match #scrutinee {
                        #(#match_arms)*
                    }
                },
            ))
        }
        IrNode::KeyedFor {
            slot_id,
            pat,
            iter,
            key_expr,
            body_tpl,
            ..
        } => {
            let body_view = generate_view_with_core(body_tpl, core);
            Some((
                *slot_id,
                quote! {
                    {
                        let mut __kx_items = ::std::vec::Vec::new();
                        for #pat in #iter {
                            let __kx_k = ::std::string::ToString::to_string(&(#key_expr));
                            let __kx_v = #body_view;
                            let __kx_html = #core::render::RenderSsrExt::render_to_string(&__kx_v);
                            let __kx_snap = #core::render::View::snapshot(&__kx_v);
                            __kx_items.push(#core::block::KeyedItemSnapshot {
                                key: ::core::convert::Into::into(__kx_k),
                                html: __kx_html,
                                snapshot: __kx_snap,
                            });
                        }
                        #core::block::DynamicSlot::KeyedList(__kx_items)
                    }
                },
            ))
        }
        IrNode::Component {
            slot_id,
            path,
            props,
            slots,
            children,
        } => {
            let call = generate_component_call(path, props, slots, children.as_deref(), core);
            Some((
                *slot_id,
                quote! {
                    {
                        let __kx_comp = #call;
                        #core::block::DynamicSlot::Component {
                            html: #core::render::RenderSsrExt::render_to_string(&__kx_comp),
                            inner: ::std::boxed::Box::new(
                                #core::render::View::snapshot(&__kx_comp),
                            ),
                        }
                    }
                },
            ))
        }
    }
}

fn generate_template_expr(tpl: &IrTemplate, core: &TokenStream) -> TokenStream {
    let template_id = tpl.template_id;
    let slot_count = tpl.slot_count;
    let static_chunks = &tpl.static_chunks;

    let ssr_stmts: Vec<TokenStream> = tpl
        .nodes
        .iter()
        .map(|node| match node {
            IrNode::StaticChunk(idx) => {
                quote! {
                    __kx_sink.buf.push_static(__KX_STATIC_CHUNKS[#idx]);
                }
            }
            IrNode::DynamicText { expr, .. } => {
                quote! {
                    #core::render::RenderSsr::render_to(&(#expr), __kx_sink);
                }
            }
            IrNode::DynamicAttr { name, expr, .. } => {
                let prefix = format!(" {name}=\"");
                quote! {
                    if let ::core::option::Option::Some(__kx_v) =
                        #core::render::IntoOptionalAttr::into_optional_attr(&(#expr))
                    {
                        __kx_sink.buf.push_static(#prefix);
                        __kx_sink.buf.push_attr_escaped(&__kx_v);
                        __kx_sink.buf.push_static("\"");
                    }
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
            IrNode::Conditional {
                cond,
                then_tpl,
                else_tpl,
                ..
            } => {
                let then_view = generate_view_with_core(then_tpl, core);
                let else_stmt = match else_tpl {
                    Some(et) => {
                        let else_view = generate_view_with_core(et, core);
                        quote! {
                            let __kx_sub = #else_view;
                            #core::render::RenderSsr::render_to(&__kx_sub, __kx_sink);
                        }
                    }
                    None => quote! {},
                };
                quote! {
                    if #cond {
                        let __kx_sub = #then_view;
                        #core::render::RenderSsr::render_to(&__kx_sub, __kx_sink);
                    } else {
                        #else_stmt
                    }
                }
            }
            IrNode::Match {
                scrutinee, arms, ..
            } => {
                let match_arms = arms.iter().map(|arm| {
                    let pat = &arm.pat;
                    let guard = arm.guard.as_ref().map(|g| quote! { if #g });
                    let body_view = generate_view_with_core(&arm.body_tpl, core);
                    quote! {
                        #pat #guard => {
                            let __kx_sub = #body_view;
                            #core::render::RenderSsr::render_to(&__kx_sub, __kx_sink);
                        }
                    }
                });
                quote! {
                    match #scrutinee {
                        #(#match_arms)*
                    }
                }
            }
            IrNode::KeyedFor {
                pat,
                iter,
                key_expr,
                body_tpl,
                emit_anchors,
                ..
            } => {
                let body_view = generate_view_with_core(body_tpl, core);
                if *emit_anchors {
                    quote! {
                        for #pat in #iter {
                            let __kx_k = ::std::string::ToString::to_string(&(#key_expr));
                            __kx_sink.buf.push_static("<!--kx:k:");
                            __kx_sink.buf.push_escaped(&__kx_k);
                            __kx_sink.buf.push_static("-->");
                            let __kx_item = #body_view;
                            #core::render::RenderSsr::render_to(&__kx_item, __kx_sink);
                            __kx_sink.buf.push_static("<!--/kx:k:");
                            __kx_sink.buf.push_escaped(&__kx_k);
                            __kx_sink.buf.push_static("-->");
                        }
                    }
                } else {
                    quote! {
                        for #pat in #iter {
                            let _ = &(#key_expr);
                            let __kx_item = #body_view;
                            #core::render::RenderSsr::render_to(&__kx_item, __kx_sink);
                        }
                    }
                }
            }
            IrNode::Component {
                path,
                props,
                slots,
                children,
                ..
            } => {
                let call = generate_component_call(path, props, slots, children.as_deref(), core);
                quote! {
                    let __kx_comp = #call;
                    #core::render::RenderSsr::render_to(&__kx_comp, __kx_sink);
                }
            }
        })
        .collect();

    let mut snap_stmts = Vec::new();
    let mut eval_slot_arms = Vec::new();
    for node in &tpl.nodes {
        if let Some((slot_id, val_expr)) = generate_slot_value_expr(node, core) {
            snap_stmts.push(quote! {
                __kx_snap.push_slot(#val_expr);
            });
            eval_slot_arms.push(quote! {
                #slot_id => {
                    *__kx_out = ::core::option::Option::Some(#val_expr);
                }
            });
        }
    }

    let event_arms: Vec<TokenStream> = tpl
        .events
        .iter()
        .map(|ev| {
            let id = ev.handler_id;
            let expr = &ev.expr;
            quote! {
                #id => {
                    #core::render::call_event_handler(&(#expr), __kx_event);
                }
            }
        })
        .collect();

    quote! {
        {
            const __KX_STATIC_CHUNKS: &[&str] = &[#(#static_chunks),*];
            #core::render::CompiledView::new(
                #core::block::WireTemplateId(#template_id),
                __KX_STATIC_CHUNKS,
                #slot_count,
                move |__kx_mode: #core::render::EvalMode<'_, '_>| {
                    match __kx_mode {
                        #core::render::EvalMode::Ssr(__kx_sink) => {
                            #(#ssr_stmts)*
                        }
                        #core::render::EvalMode::Snapshot(__kx_snap) => {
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
                        } => {
                            match __kx_handler_id {
                                #(#event_arms)*
                                _ => {}
                            }
                        }
                    }
                },
            )
        }
    }
}
