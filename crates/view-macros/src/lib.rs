#![forbid(unsafe_code)]

mod codegen;
mod custom_nodes;
mod elements_map;
mod ir;
mod preprocess;

use proc_macro::TokenStream;
use rstml::Parser;

use crate::custom_nodes::make_parser_config;
use crate::ir::lower_nodes;
use crate::preprocess::preprocess_tokens;

/// Unified `view!` procedural macro for `kxed-view`.
///
/// Parses HTML5, void elements, boolean attributes, Alpine (`x-*` / `@click` / `:class`),
/// attribute spreads (`..attrs` / `{..attrs}`), reactive events (`on:click=...`),
/// components (`<Card title=...>`), named slots (`<slot:header>`), and control flow
/// (`@if` / `@for ... key=...` / `@match`) via `rstml 0.13.1`, lowers to a unified
/// compile-time IR (static chunk coalescing, `<!--kx:*-->` anchor injection, JS-safe
/// `WireTemplateId(u32)`, compile-time `GlobalAttributes` & element attribute checking),
/// and emits a single `CompiledView` supporting SSR, `BlockSnapshot`, and Reactive modes.
#[proc_macro]
pub fn view(input: TokenStream) -> TokenStream {
    expand_view(input.into()).into()
}

fn expand_view(input: proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    let normalized = preprocess_tokens(input);
    let (nodes, diagnostics) = Parser::new(make_parser_config())
        .parse_recoverable(normalized)
        .split_vec();

    let mut error_tokens = proc_macro2::TokenStream::new();
    for diag in diagnostics {
        error_tokens.extend(diag.emit_as_expr_tokens());
    }

    match lower_nodes(&nodes) {
        Ok(tpl) => {
            let generated = codegen::generate_view(&tpl);
            if error_tokens.is_empty() {
                generated
            } else {
                quote::quote! {
                    {
                        #error_tokens
                        #generated
                    }
                }
            }
        }
        Err(errs) => {
            for e in errs {
                error_tokens.extend(e.to_compile_error());
            }
            error_tokens
        }
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;
    use rstml::Parser;

    use crate::codegen::generate_view_with_core;
    use crate::custom_nodes::make_parser_config;
    use crate::ir::{lower_nodes, IrNode};
    use crate::preprocess::preprocess_tokens;

    fn parse_to_ir(tokens: proc_macro2::TokenStream) -> crate::ir::IrTemplate {
        let normalized = preprocess_tokens(tokens);
        let (nodes, diags) = Parser::new(make_parser_config())
            .parse_recoverable(normalized)
            .split_vec();
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        lower_nodes(&nodes).expect("IR lowering should succeed")
    }

    #[test]
    fn ir_coalesces_pure_static_html_into_single_chunk() {
        let tpl = parse_to_ir(quote! {
            <section class="hero" id="top">
                <h1>"Hello & Welcome"</h1>
                <p>"Static <escaped>"</p>
                <input type="text" disabled>
                <br>
            </section>
        });
        assert_eq!(tpl.static_chunks.len(), 1);
        assert_eq!(tpl.slot_count, 0);
        assert_eq!(
            tpl.static_chunks[0],
            r#"<section class="hero" id="top"><h1>Hello &amp; Welcome</h1><p>Static &lt;escaped&gt;</p><input type="text" disabled><br></section>"#
        );
        assert_ne!(tpl.template_id, 0);
    }

    #[test]
    fn ir_handles_reactive_counter_exact_syntax() {
        let tpl = parse_to_ir(quote! {
            <div>
                <span>{count.get()}</span>
                <button on:click=move || count.update(|n| *n += 1)>"增加"</button>
            </div>
        });
        assert_eq!(tpl.slot_count, 1);
        assert_eq!(tpl.events.len(), 1);
        assert_eq!(tpl.events[0].handler_id, 0);
        assert_eq!(tpl.events[0].event, "click");
        assert_eq!(tpl.static_chunks.len(), 3);
        assert_eq!(tpl.static_chunks[0], "<div><span>");
        assert_eq!(tpl.static_chunks[1], "</span><button");
        assert_eq!(tpl.static_chunks[2], ">增加</button></div>");
        assert!(matches!(
            tpl.nodes[1],
            IrNode::DynamicText {
                slot_id: 0,
                emit_anchors: true,
                ..
            }
        ));
        assert!(matches!(
            &tpl.nodes[3],
            IrNode::EventAttr {
                event_name,
                handler_id: 0,
            } if event_name == "click"
        ));
    }

    #[test]
    fn ir_handles_alpine_shorthands_and_bare_spread() {
        let tpl = parse_to_ir(quote! {
            <div
                class="box"
                x-data="{ open: false }"
                @click.prevent="open = !open"
                :class="open ? 'open' : ''"
                ..extra
            >
                <span>{title}</span>
            </div>
        });
        assert_eq!(tpl.slot_count, 2);
        assert!(tpl.static_chunks[0].contains(r#"@click.prevent="open = !open""#));
        assert!(tpl.static_chunks[0].contains(r#":class="open ? 'open' : ''""#));
        assert!(matches!(tpl.nodes[1], IrNode::AttrSpread { slot_id: 0, .. }));
        // Only `class` should be in attr_checks (not x-data / @click / :class)
        assert_eq!(tpl.attr_checks.len(), 1);
        assert_eq!(tpl.attr_checks[0].element_struct, "Div");
        assert_eq!(tpl.attr_checks[0].attr_ident, "class");
    }

    #[test]
    fn ir_handles_if_for_match_and_component_slots() {
        let tpl = parse_to_ir(quote! {
            <main>
                @if show {
                    <p>"Shown"</p>
                } else if alt {
                    <p>"Alt"</p>
                } else {
                    <p>"Hidden"</p>
                }
                @for row in &rows key=row.id {
                    <tr><td>{&row.name}</td></tr>
                }
                @match status {
                    Status::Ok => { <span>"OK"</span> },
                    _ => { <span>"ERR"</span> },
                }
                <Card title="Profile">
                    <slot:header><h2>"Top"</h2></slot:header>
                    <p>"Body"</p>
                </Card>
            </main>
        });
        assert_eq!(tpl.slot_count, 4);
        let code_str = generate_view_with_core(&tpl, &quote!(::kxed_view_core)).to_string();
        assert!(code_str.contains("<!--kx:b:0-->"));
        assert!(code_str.contains("<!--/kx:b:0-->"));
        assert!(code_str.contains("<!--kx:b:1-->"));
        assert!(code_str.contains("<!--/kx:b:1-->"));
        assert!(code_str.contains("<!--kx:b:2-->"));
        assert!(code_str.contains("<!--/kx:b:2-->"));
        assert!(code_str.contains("<!--kx:b:3-->"));
        assert!(code_str.contains("<!--/kx:b:3-->"));
    }

    #[test]
    fn ir_rejects_unsafe_javascript_url_at_compile_time() {
        let normalized = preprocess_tokens(quote! {
            <a href="javascript:alert(1)">"bad"</a>
        });
        let (nodes, diags) = Parser::new(make_parser_config())
            .parse_recoverable(normalized)
            .split_vec();
        assert!(diags.is_empty());
        let errs = lower_nodes(&nodes).expect_err("javascript: URL must be rejected");
        assert!(errs[0].to_string().contains("unsafe URL scheme"));
    }

    #[test]
    fn codegen_produces_valid_rust_expr_targeting_kxed_view_core() {
        let tpl = parse_to_ir(quote! {
            <div class="counter">
                <span>{count.get()}</span>
                <button disabled={is_locked} on:click=move || count.update(|n| *n += 1)>"+"</button>
            </div>
        });
        let core = quote!(::kxed_view_core);
        let ts = generate_view_with_core(&tpl, &core);
        let code_str = ts.to_string();
        assert!(code_str.contains(":: kxed_view_core :: render :: CompiledView :: new"));
        assert!(code_str.contains(":: kxed_view_core :: block :: WireTemplateId"));
        assert!(code_str.contains(":: kxed_view_core :: render :: RenderSsr :: to_dynamic_slot"));
        assert!(code_str.contains(":: kxed_view_core :: block :: DynamicSlot :: BoolAttr"));
        assert!(code_str.contains(":: kxed_view_core :: elements :: GlobalAttributes"));
        assert!(code_str.contains(":: kxed_view_core :: elements :: Div . class"));
        assert!(code_str.contains(":: kxed_view_core :: elements :: Button . disabled"));
        assert!(code_str.contains("__kx_sink . buf . push_static"));
        // Verify the entire generated TokenStream parses as a valid Rust expression.
        syn::parse2::<syn::Expr>(ts).expect("generated code must be a valid syn::Expr");
    }

    #[test]
    fn codegen_nested_if_is_linear_single_leaf_copy() {
        let tpl = parse_to_ir(quote! {
            <div>
                @if a {
                    @if b {
                        @if c {
                            @if d {
                                @if e {
                                    <p>"KX_UNIQUE_LEAF"</p>
                                }
                            }
                        }
                    }
                }
            </div>
        });
        let core = quote!(::kxed_view_core);
        let ts = generate_view_with_core(&tpl, &core);
        let code_str = ts.to_string();
        assert_eq!(
            code_str.matches("KX_UNIQUE_LEAF").count(),
            1,
            "5-level nested @if must expand leaf exactly once (O(n) linear)"
        );
        syn::parse2::<syn::Expr>(ts).expect("generated code must be a valid syn::Expr");
    }

    #[test]
    fn rstml_error_recovery_preserves_ast_on_incomplete_expr() {
        let normalized = preprocess_tokens(quote! {
            <div><span>{user.}</span><p>"ok"</p></div>
        });
        let (nodes, diags) = Parser::new(make_parser_config())
            .parse_recoverable(normalized)
            .split_vec();
        assert!(!diags.is_empty());
        assert_eq!(nodes.len(), 1);
    }
}
