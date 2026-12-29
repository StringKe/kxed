//! 组合字段的 disabled 与 readonly 整体传递：不出增删、排序、复制、上传后移除这些集合按钮，条目里的子字段随外层按禁用或只读渲染。

use crate::sdui::schema::ClosureCtx;
use crate::sdui::{
    Builder, BuilderType, FileUpload, KeyValue, RenderOperation, Repeater, RepeaterColumn, Schema,
    SchemaComponent, SchemaComponentExt, TagsInput, TextInput, Viewer,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render(state: Value, component: impl SchemaComponent) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    component.render_schema_to_string(&ctx)
}

/// 含 `needle` 的那个开始标签。
fn tag_with<'a>(html: &'a str, needle: &str) -> &'a str {
    let at = html
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} in {html}"));
    let start = html[..at].rfind('<').expect("tag start");
    let end = at + html[at..].find('>').expect("tag end");
    &html[start..end]
}

fn lines() -> Repeater {
    Repeater::make("lines")
        .schema(
            Schema::new()
                .component(TextInput::make("qty"))
                .component(TagsInput::make("labels")),
        )
        .cloneable()
}

fn stored_lines() -> Value {
    json!({"lines": [{"id": "a", "qty": "1", "labels": ["x"]}, {"id": "b", "qty": "2"}]})
}

const ITEM_BUTTONS: [&str; 4] = [
    "data-livecell-click=\"$field.add\"",
    "data-livecell-click=\"$field.remove\"",
    "data-livecell-click=\"$field.reorder\"",
    "data-livecell-click=\"$field.duplicate\"",
];
const TAG_REMOVE: &str = "class=\"kxed-close-button kxed-tag-close\"";

fn assert_no_collection_buttons(html: &str) {
    for button in ITEM_BUTTONS
        .iter()
        .chain([&TAG_REMOVE, &"data-livecell-reorder-params"])
    {
        assert!(!html.contains(button), "{button} in {html}");
    }
}

#[test]
fn a_disabled_or_readonly_repeater_renders_no_item_buttons_and_locks_its_children() {
    let editable = render(stored_lines(), lines());
    for button in ITEM_BUTTONS.iter().chain([&TAG_REMOVE]) {
        assert!(editable.contains(button), "{button} in {editable}");
    }
    for (locked, state, other) in [
        (lines().disabled(), " disabled", " readonly"),
        (lines().readonly(), " readonly", " disabled"),
    ] {
        let html = render(stored_lines(), locked);
        assert_no_collection_buttons(&html);
        let qty = tag_with(&html, "name=\"lines.0.qty\"");
        assert!(qty.contains(state), "子字段随外层锁定：{qty}");
        assert!(!qty.contains(other), "只读与禁用不混用：{qty}");
        assert!(!qty.contains("data-livecell-bind"), "{qty}");
    }
    let table = Repeater::make("lines")
        .table([RepeaterColumn::new("Qty").component(TextInput::make("qty"))])
        .disabled();
    let html = render(stored_lines(), table);
    assert_no_collection_buttons(&html);
    assert!(
        tag_with(&html, "name=\"lines.1.qty\"").contains(" disabled"),
        "{html}"
    );
}

#[test]
fn a_readonly_key_value_keeps_its_rows_readable_without_add_delete_or_reorder() {
    let state = json!({"meta": [{"key": "env", "value": "prod"}, {"key": "tier", "value": "a"}]});
    let buttons = [
        "data-livecell-click=\"$field.add\"",
        "data-livecell-click=\"$field.remove\"",
        "data-livecell-click=\"$field.reorder\"",
    ];
    let editable = render(state.clone(), KeyValue::make("meta").reorderable());
    for button in buttons {
        assert!(editable.contains(button), "{button} in {editable}");
    }
    let readonly = render(
        state.clone(),
        KeyValue::make("meta").reorderable().readonly(),
    );
    let disabled = render(state, KeyValue::make("meta").reorderable().disabled());
    for (html, attribute) in [(&readonly, " readonly"), (&disabled, " disabled")] {
        for button in buttons {
            assert!(!html.contains(button), "{button} in {html}");
        }
        assert!(
            tag_with(html, "value=\"prod\"").contains(attribute),
            "{html}"
        );
    }
}

#[test]
fn a_disabled_builder_drops_the_block_picker_and_block_actions() {
    let builder = || {
        Builder::make("content")
            .types([BuilderType::new("hero", "Hero")
                .schema(Schema::new().component(TextInput::make("headline")))])
            .cloneable()
    };
    let state = json!({"content": [{"id": "1", "kind": "hero", "headline": "Ship"}, {"id": "2", "kind": "hero"}]});
    let editable = render(state.clone(), builder());
    assert!(
        editable.contains("class=\"kxed-builder-types kxed-button-group\""),
        "{editable}"
    );
    let html = render(state, builder().disabled());
    assert_no_collection_buttons(&html);
    assert!(!html.contains("kxed-builder-types"), "{html}");
    let headline = tag_with(&html, "name=\"content.0.headline\"");
    assert!(headline.contains(" disabled"), "{headline}");
}

#[test]
fn a_disabled_or_readonly_upload_keeps_download_but_not_delete_or_reorder() {
    let file = |token: &str, name: &str| json!({"token": token, "name": name, "content_type": "application/pdf", "size": 10});
    let state = json!({"files": [file("t/a", "a.pdf"), file("t/b", "b.pdf")]});
    let upload = || {
        FileUpload::make("files")
            .unverified_tokens()
            .multiple()
            .reorderable()
            .downloadable()
            .file_url(|ctx: &ClosureCtx| {
                let token = ctx.get("token").and_then(Value::as_str).unwrap_or_default();
                format!("/files/{token}")
            })
    };
    let delete = "data-livecell-click=\"$field.remove\"";
    let editable = render(state.clone(), upload());
    assert!(editable.contains(delete), "{editable}");
    assert!(editable.contains(ITEM_BUTTONS[2]), "{editable}");
    assert!(
        !tag_with(&editable, "type=\"file\"").contains(" disabled"),
        "{editable}"
    );
    for locked in [upload().disabled(), upload().readonly()] {
        let html = render(state.clone(), locked);
        assert!(!html.contains(delete), "{html}");
        assert!(!html.contains(ITEM_BUTTONS[2]), "{html}");
        assert!(html.contains("download=\"a.pdf\""), "{html}");
        assert!(
            tag_with(&html, "type=\"file\"").contains(" disabled"),
            "{html}"
        );
    }
}

fn toggle_count(html: &str) -> usize {
    html.split("<button")
        .skip(1)
        .filter_map(|button| button.split_once('>'))
        .filter(|(tag, _)| tag.contains(" aria-pressed=\"false\"") && tag.contains(" aria-label="))
        .count()
}

#[test]
fn conditional_disabling_hides_both_kinds_of_reveal_button() {
    use crate::sdui::SecretInput;

    for disabled in [false, true] {
        for reveal in [false, true] {
            let state = json!({"locked": disabled});
            let locked = |ctx: &ClosureCtx<'_>| ctx.get("locked") == Some(&Value::Bool(true));
            let text = TextInput::make("pin")
                .password()
                .revealable_if(reveal)
                .disabled_if(locked);
            let secret = SecretInput::make("pin")
                .revealable_if(reveal)
                .disabled_if(locked);
            let counts = [render(state.clone(), text), render(state, secret)].map(|html| {
                let input = tag_with(&html, "name=\"pin\"");
                assert_eq!(input.contains(" disabled"), disabled, "{input}");
                toggle_count(&html)
            });
            assert_eq!(
                counts,
                [usize::from(reveal && !disabled); 2],
                "disabled={disabled}, reveal={reveal}"
            );
        }
    }
}

#[test]
fn locked_repeater_rows_keep_no_active_reveal_buttons() {
    use crate::sdui::SecretInput;

    for rows in 1..=3 {
        let lines: Vec<_> = (0..rows)
            .map(|i| json!({"id": format!("row-{i}")}))
            .collect();
        for lock in ["editable", "disabled", "readonly"] {
            let group = Repeater::make("lines").schema(
                Schema::new()
                    .component(TextInput::make("pin").password().revealable())
                    .component(SecretInput::make("token").revealable()),
            );
            let group = match lock {
                "disabled" => group.disabled(),
                "readonly" => group.readonly(),
                _ => group,
            };
            let html = render(json!({"lines": lines}), group);
            for index in 0..rows {
                for field in ["pin", "token"] {
                    let input = tag_with(&html, &format!("name=\"lines.{index}.{field}\""));
                    for state in ["disabled", "readonly"] {
                        assert_eq!(
                            input.contains(&format!(" {state}")),
                            lock == state,
                            "{lock}, {input}"
                        );
                    }
                }
            }
            let expected = if lock == "editable" { rows * 2 } else { 0 };
            assert_eq!(toggle_count(&html), expected, "rows={rows}, lock={lock}");
        }
    }
}
