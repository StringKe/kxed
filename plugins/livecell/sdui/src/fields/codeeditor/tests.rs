use super::{CodeEditor, CodeLanguage};

fn descriptors(html: &crate::Html) -> String {
    format!("{:?}", html.assets().descriptors())
}

#[test]
fn code_editor_stacks_the_highlight_layer_under_the_textarea() {
    let html = CodeEditor::make("snippet")
        .language(CodeLanguage::Rust)
        .value("fn main() {}")
        .line_numbers()
        .render();
    let assets = descriptors(&html);
    let markup = html.into_string();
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
    let markup = CodeEditor::make("snippet").render().into_string();
    let start = markup.find("<pre").expect("highlight layer");
    let tag = &markup[start..start + markup[start..].find('>').expect("pre tag end")];
    assert!(tag.contains("aria-hidden=\"true\""), "{tag}");
    assert!(tag.contains("tabindex=\"-1\""), "{tag}");
}

#[test]
fn the_textarea_is_named_by_a_label_even_without_an_explicit_one() {
    let markup = CodeEditor::make("snippet").render().into_string();
    assert!(
        markup.contains("<label id=\"snippet-label\" class=\"kxed-label kxed-sr-only\" for=\"snippet\">Snippet</label>"),
        "{markup}"
    );
    assert!(markup.contains("<textarea"), "{markup}");
    assert!(markup.contains("id=\"snippet\""), "{markup}");
}

#[test]
fn only_the_selected_language_component_is_loaded() {
    let rust = descriptors(
        &CodeEditor::make("snippet")
            .language(CodeLanguage::Rust)
            .render(),
    );
    assert!(!rust.contains("prism-python"));
    assert!(!rust.contains("prism-yaml"));

    let plain = CodeEditor::make("snippet").render();
    let assets = descriptors(&plain);
    assert!(assets.contains("vendor/prism.min.js"));
    assert!(!assets.contains("vendor/prism-"));
    assert!(plain.into_string().contains("class=\"language-none\""));

    let markup = CodeEditor::make("snippet")
        .language(CodeLanguage::JavaScript)
        .render()
        .into_string();
    assert!(markup.contains("class=\"language-javascript\""));
}

#[test]
fn gutter_line_numbers_match_the_value_line_count() {
    let markup = CodeEditor::make("snippet")
        .value("a\nb\nc")
        .line_numbers()
        .render()
        .into_string();
    assert!(markup.contains(">1\n2\n3</div>"));
    assert!(!CodeEditor::make("snippet")
        .value("a\nb")
        .render()
        .into_string()
        .contains("kxed-code-editor-gutter"));
}

#[test]
fn textarea_carries_an_extra_leading_newline_for_the_parser_to_drop() {
    let markup = CodeEditor::make("snippet")
        .value("\nfirst")
        .render()
        .into_string();
    assert!(markup.contains("x-ref=\"input\">\n\nfirst</textarea>"));
}

#[test]
fn code_content_stays_text_in_both_layers() {
    let markup = CodeEditor::make("snippet")
        .value("<script>alert(1)</script>")
        .render()
        .into_string();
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
    let default = CodeEditor::make("snippet").render().into_string();
    assert!(default.contains("x-data=\"{tab:&quot;  &quot;,"));
    assert!(default.contains("x-on:keydown.tab=\"indent($event,$refs)\""));

    let spaces = CodeEditor::make("snippet")
        .indent_size(4u16)
        .render()
        .into_string();
    assert!(spaces.contains("x-data=\"{tab:&quot;    &quot;,"));

    let tabs = CodeEditor::make("snippet")
        .indent_with_tabs()
        .render()
        .into_string();
    assert!(tabs.contains("x-data=\"{tab:&quot;\\t&quot;,"));
}

#[test]
fn scroll_sync_and_first_paint_are_wired_to_the_same_refs() {
    let markup = CodeEditor::make("snippet").render().into_string();
    assert!(markup.contains("x-init=\"$nextTick(()=&gt;paint($refs))\""));
    assert!(markup.contains("x-on:input=\"paint($refs)\""));
    assert!(markup.contains("x-on:scroll=\"follow($refs)\""));
}

#[test]
fn live_binding_turns_the_textarea_into_the_write_surface() {
    let inert = CodeEditor::make("snippet").render().into_string();
    assert!(!inert.contains("data-livecell-model"));

    let live = CodeEditor::make("snippet")
        .rows(20u16)
        .live()
        .render()
        .into_string();
    assert!(live.contains("data-livecell-model=\"field:snippet\""));
    assert!(live.contains("rows=\"20\""));
    assert!(live.contains("wrap=\"off\""));
    assert!(live.contains("spellcheck=\"false\""));
}

/// descriptor 的顺序就是页面里的加载顺序，因此断言取顺序而不是集合。
fn asset_keys(html: &crate::Html) -> Vec<String> {
    html.assets()
        .descriptors()
        .iter()
        .map(|descriptor| descriptor.key().to_string())
        .collect()
}

#[test]
fn prism_core_is_registered_before_the_language_component() {
    let keys = asset_keys(
        &CodeEditor::make("snippet")
            .language(CodeLanguage::Sql)
            .render(),
    );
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
    for (language, token) in [
        (CodeLanguage::Rust, "rust"),
        (CodeLanguage::Json, "json"),
        (CodeLanguage::Bash, "bash"),
        (CodeLanguage::Sql, "sql"),
        (CodeLanguage::Python, "python"),
        (CodeLanguage::Yaml, "yaml"),
        (CodeLanguage::Toml, "toml"),
    ] {
        let html = CodeEditor::make("snippet").language(language).render();
        let keys = asset_keys(&html);
        let component = format!("vendor/prism-{token}.min.js");
        assert!(
            keys.iter().any(|key| key.contains(component.as_str())),
            "{keys:?}"
        );
        let markup = html.into_string();
        assert!(
            markup.contains(&format!("class=\"language-{token}\"")),
            "{markup}"
        );
    }
}

#[test]
fn grammars_that_ship_inside_the_core_add_no_component_file() {
    for (language, token) in [
        (CodeLanguage::Markup, "markup"),
        (CodeLanguage::Css, "css"),
        (CodeLanguage::Clike, "clike"),
        (CodeLanguage::JavaScript, "javascript"),
    ] {
        let html = CodeEditor::make("snippet").language(language).render();
        let keys = asset_keys(&html);
        assert!(
            !keys.iter().any(|key| key.contains("vendor/prism-")),
            "{keys:?}"
        );
        let markup = html.into_string();
        assert!(
            markup.contains(&format!("class=\"language-{token}\"")),
            "{markup}"
        );
    }
}

#[test]
fn the_highlight_layer_is_written_as_text_never_as_markup() {
    let markup = CodeEditor::make("snippet").render().into_string();
    assert!(markup.contains("c.textContent=i.value"), "{markup}");
    assert!(!markup.contains("innerHTML"), "{markup}");
}

#[test]
fn the_morph_repaint_never_bubbles_back_into_the_model_listener() {
    let assets = descriptors(&CodeEditor::make("snippet").render());
    assert!(assets.contains("kxed:morph.updated"), "{assets}");
    // 冒泡的 input 事件会命中 document 上的 livecell model 监听，morph 与回传互相触发成环。
    assert!(!assets.contains("bubbles"), "{assets}");
}
