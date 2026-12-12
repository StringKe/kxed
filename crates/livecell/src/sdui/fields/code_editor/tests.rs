use super::{CodeEditor, CodeSyntax};
use crate::sdui::{ClosureCtx, SchemaComponentExt, ViewAsset};

fn strip_kx_anchors(html: &str) -> String {
    let mut no_comments = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("<!--") {
        no_comments.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        if after.starts_with("kx:") || after.starts_with("/kx:") {
            if let Some(end) = after.find("-->") {
                rest = &after[end + 3..];
                continue;
            }
        }
        no_comments.push_str("<!--");
        rest = after;
    }
    no_comments.push_str(rest);
    let mut out = String::with_capacity(no_comments.len());
    let mut rest = no_comments.as_str();
    while let Some(pos) = rest.find(" data-kx-s=\"") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + " data-kx-s=\"".len()..];
        if let Some(end) = after.find('"') {
            let val = &after[..end];
            if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(" data-kx-s=\"");
        rest = after;
    }
    out.push_str(rest);
    out
}

fn descriptors(assets: &kxed_view::Assets) -> String {
    format!("{:?}", assets.items())
}

#[test]
fn code_editor_stacks_the_highlight_layer_under_the_textarea() {
    let (markup, view_assets) = CodeEditor::make("snippet")
        .syntax(CodeSyntax::Rust)
        .value("fn main() {}")
        .with_line_numbers()
        .render_schema_with_assets(&ClosureCtx::empty());
    let assets = descriptors(&view_assets);
    assert!(markup.contains("class=\"kxed-code-editor-wrap\""));
    assert!(markup.contains("class=\"kxed-code-editor-gutter\""));
    assert!(markup.contains("class=\"kxed-code-editor-highlight\""));
    assert!(markup.contains("class=\"language-rust\""));
    assert!(markup.contains("class=\"kxed-input kxed-code-editor\""));
    assert!(markup.contains("x-ref=\"highlight\""));
    assert!(markup.contains("x-ref=\"code\""));
    assert!(markup.contains("x-ref=\"input\""));
    assert!(assets.contains("codeeditor.css"));
    assert!(assets.contains("vendor/prism.min.js"));
    assert!(assets.contains("vendor/prism-rust.min.js"));
}

#[test]
fn the_hidden_highlight_layer_stays_out_of_the_tab_order() {
    let markup = CodeEditor::make("snippet").render_to_string();
    let start = markup.find("<pre").expect("highlight layer");
    let tag = &markup[start..start + markup[start..].find('>').expect("pre tag end")];
    assert!(tag.contains("aria-hidden=\"true\""), "{tag}");
    assert!(tag.contains("tabindex=\"-1\""), "{tag}");
}

#[test]
fn the_textarea_is_named_by_a_label_even_without_an_explicit_one() {
    let markup = strip_kx_anchors(&CodeEditor::make("snippet").render_to_string());
    assert!(
        markup.contains("<label id=\"snippet-label\" class=\"kxed-label kxed-sr-only\" for=\"snippet\">Snippet</label>"),
        "{markup}"
    );
    assert!(markup.contains("<textarea"), "{markup}");
    assert!(markup.contains("id=\"snippet\""), "{markup}");
}

#[test]
fn only_the_selected_language_component_is_loaded() {
    let (_, rust_assets) = CodeEditor::make("snippet")
        .syntax(CodeSyntax::Rust)
        .render_schema_with_assets(&ClosureCtx::empty());
    let rust = descriptors(&rust_assets);
    assert!(!rust.contains("prism-python"));
    assert!(!rust.contains("prism-yaml"));

    let (plain_markup, plain_assets) =
        CodeEditor::make("snippet").render_schema_with_assets(&ClosureCtx::empty());
    let assets = descriptors(&plain_assets);
    assert!(assets.contains("vendor/prism.min.js"));
    assert!(!assets.contains("vendor/prism-"));
    assert!(plain_markup.contains("class=\"language-none\""));

    let markup = CodeEditor::make("snippet")
        .syntax(CodeSyntax::JavaScript)
        .render_to_string();
    assert!(markup.contains("class=\"language-javascript\""));
}

#[test]
fn gutter_line_numbers_match_the_value_line_count() {
    let markup = CodeEditor::make("snippet")
        .value("a\nb\nc")
        .with_line_numbers()
        .render_to_string();
    assert!(markup.contains("><!--kx:t-->1\n2\n3<!--/kx:t--></div>"));
    assert!(!CodeEditor::make("snippet")
        .value("a\nb")
        .render_to_string()
        .contains("kxed-code-editor-gutter"));
}

#[test]
fn textarea_carries_an_extra_leading_newline_for_the_parser_to_drop() {
    let markup = strip_kx_anchors(
        &CodeEditor::make("snippet")
            .value("\nfirst")
            .render_to_string(),
    );
    assert!(markup.contains("x-ref=\"input\">\n\nfirst</textarea>"));
}

#[test]
fn code_content_stays_text_in_both_layers() {
    let markup = CodeEditor::make("snippet")
        .value("<script>alert(1)</script>")
        .render_to_string();
    assert!(!markup.contains("<script>"));
    assert_eq!(
        markup
            .matches("&lt;script&gt;alert(1)&lt;/script&gt;")
            .count(),
        2
    );
}

#[test]
fn indentation_width_reaches_the_tab_handler() {
    let default = CodeEditor::make("snippet").render_to_string();
    assert!(default.contains("x-data=\"kxedCodeEditor({&quot;tab&quot;:&quot;  &quot;})\""));
    assert!(default.contains("x-on:keydown.tab=\"indent($event)\""));
    crate::sdui::csp_subset::assert_csp_subset(&default);

    let spaces = CodeEditor::make("snippet")
        .indent_size(4u16)
        .render_to_string();
    assert!(spaces.contains("kxedCodeEditor({&quot;tab&quot;:&quot;    &quot;})"));

    let tabs = CodeEditor::make("snippet")
        .indent_with_tabs()
        .render_to_string();
    assert!(tabs.contains("kxedCodeEditor({&quot;tab&quot;:&quot;\\t&quot;})"));
}

#[test]
fn scroll_sync_and_repaint_are_wired_to_the_runtime_component() {
    let markup = CodeEditor::make("snippet").render_to_string();
    assert!(!markup.contains("x-init"), "{markup}");
    assert!(markup.contains("x-on:input=\"paint()\""));
    assert!(markup.contains("x-on:scroll=\"follow()\""));
}

#[test]
fn live_binding_turns_the_textarea_into_the_write_surface() {
    let inert = CodeEditor::make("snippet").render_to_string();
    assert!(!inert.contains("data-livecell-model"));

    let live = CodeEditor::make("snippet")
        .rows(20u16)
        .live()
        .render_to_string();
    assert!(live.contains("data-livecell-model=\"field:snippet\""));
    assert!(live.contains("rows=\"20\""));
    assert!(live.contains("wrap=\"off\""));
    assert!(live.contains("spellcheck=\"false\""));
}

/// descriptor 的顺序就是页面里的加载顺序，因此断言取顺序而不是集合。
fn asset_keys(assets: &kxed_view::Assets) -> Vec<String> {
    assets
        .items()
        .iter()
        .map(|asset| match asset {
            ViewAsset::StyleSheet { href, .. } => href.clone(),
            ViewAsset::Script { src, .. } => src.clone(),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn prism_core_is_registered_before_the_language_component() {
    let (_, assets) = CodeEditor::make("snippet")
        .syntax(CodeSyntax::Sql)
        .render_schema_with_assets(&ClosureCtx::empty());
    let keys = asset_keys(&assets);
    let core = keys
        .iter()
        .position(|key| key.contains("vendor/prism.min.js"))
        .expect("prism core");
    let grammar = keys
        .iter()
        .position(|key| key.contains("vendor/prism-sql.min.js"))
        .expect("sql grammar");
    assert!(core < grammar, "{keys:?}");
}

#[test]
fn every_vendored_grammar_brings_its_own_component_and_class() {
    for (syntax, token) in [
        (CodeSyntax::Rust, "rust"),
        (CodeSyntax::Json, "json"),
        (CodeSyntax::Bash, "bash"),
        (CodeSyntax::Sql, "sql"),
        (CodeSyntax::Python, "python"),
        (CodeSyntax::Yaml, "yaml"),
        (CodeSyntax::Toml, "toml"),
    ] {
        let (markup, assets) = CodeEditor::make("snippet")
            .syntax(syntax)
            .render_schema_with_assets(&ClosureCtx::empty());
        let keys = asset_keys(&assets);
        let component = format!("vendor/prism-{token}.min.js");
        assert!(
            keys.iter().any(|key| key.contains(component.as_str())),
            "{keys:?}"
        );
        assert!(
            markup.contains(&format!("class=\"language-{token}\"")),
            "{markup}"
        );
    }
}

#[test]
fn grammars_that_ship_inside_the_core_add_no_component_file() {
    for (syntax, token) in [
        (CodeSyntax::Markup, "markup"),
        (CodeSyntax::Css, "css"),
        (CodeSyntax::Clike, "clike"),
        (CodeSyntax::JavaScript, "javascript"),
    ] {
        let (markup, assets) = CodeEditor::make("snippet")
            .syntax(syntax)
            .render_schema_with_assets(&ClosureCtx::empty());
        let keys = asset_keys(&assets);
        assert!(
            !keys.iter().any(|key| key.contains("vendor/prism-")),
            "{keys:?}"
        );
        assert!(
            markup.contains(&format!("class=\"language-{token}\"")),
            "{markup}"
        );
    }
}
