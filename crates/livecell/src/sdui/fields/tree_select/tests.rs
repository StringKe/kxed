//! TreeSelect 的合同：取值来自 field store、三种回显策略、只读与禁用不输出动作、校验错误外壳，以及 `tree_select` 规则拒绝树里不存在的 id。

use crate::sdui::schema::{field::AsField, ClosureCtx};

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
use crate::sdui::{
    RenderOperation, SchemaComponentExt, ShowChecked, TreeNode, TreeSelect, TreeState, Viewer,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const UNKNOWN: &str = "The Region field contains an option that does not exist";

fn state() -> TreeState {
    TreeState::new(
        "regions",
        [
            TreeNode::new("asia", "Asia").children([
                TreeNode::new("cn", "China").leaf(),
                TreeNode::new("jp", "Japan").leaf(),
            ]),
            TreeNode::new("eu", "Europe").children([
                TreeNode::new("de", "Germany").leaf(),
                TreeNode::new("fr", "France").leaf().disabled(),
            ]),
        ],
    )
}

fn render(store: Value, errors: BTreeMap<String, Vec<String>>, select: TreeSelect) -> String {
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &store, &viewer, RenderOperation::Direct, false);
    let html = select.render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

fn validate(store: Value, select: &TreeSelect) -> Vec<String> {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &store, &viewer, RenderOperation::Event, false);
    select.as_field().validate(&ctx)
}

#[test]
fn search_box_is_named_after_the_field_label() {
    let html = render(
        json!({}),
        BTreeMap::new(),
        TreeSelect::make("region", &state())
            .label("Area")
            .searchable(),
    );
    assert!(html.contains("aria-label=\"Search Area\""), "{html}");
    assert!(html.contains("placeholder=\"Search\""), "{html}");
}

#[test]
fn single_select_shows_the_stored_label_and_a_tree_panel() {
    let html = render(
        json!({"region": "jp"}),
        BTreeMap::new(),
        TreeSelect::make("region", &state()).label("Region"),
    );
    assert!(
        html.contains("role=\"combobox\"") && html.contains("aria-haspopup=\"tree\""),
        "{html}"
    );
    assert!(html.contains("aria-controls=\"region-tree\""), "{html}");
    assert!(
        strip_kx_anchors(&html).contains(">Japan<span class=\"kxed-combobox-chevron\""),
        "{html}"
    );
    assert!(
        html.contains("type=\"hidden\"") && html.contains("value=\"jp\""),
        "{html}"
    );
    assert!(html.contains("x-show=\"open\""), "{html}");
    assert!(html.contains("role=\"tree\""), "{html}");
    assert!(
        html.contains("x-on:click=\"open = false\""),
        "单选选中后收起面板\n{html}"
    );
    assert!(
        html.contains("data-livecell-click=\"$tree.regions.$select\""),
        "{html}"
    );
}

#[test]
fn an_empty_value_shows_the_placeholder() {
    let html = strip_kx_anchors(&render(
        json!({}),
        BTreeMap::new(),
        TreeSelect::make("region", &state()).placeholder("Pick a region"),
    ));
    assert!(
        html.contains("kxed-tree-select-placeholder\">Pick a region</span>"),
        "{html}"
    );
}

#[test]
fn the_trigger_sits_in_the_shared_picker_shell() {
    let html = render(
        json!({}),
        BTreeMap::new(),
        TreeSelect::make("region", &state()),
    );
    assert!(
        html.contains("class=\"kxed-picker-root kxed-tree-select\""),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-input kxed-tree-select-trigger\""),
        "{html}"
    );
    // 右侧是装饰性的上下箭头，画在触发器里，不进可访问树。
    let html = strip_kx_anchors(&html);
    let trigger = &html[html.find("kxed-tree-select-trigger").expect("trigger")..];
    let trigger = &trigger[..trigger.find("</div>").expect("trigger closes")];
    assert!(
        trigger.contains("<span class=\"kxed-combobox-chevron\" aria-hidden=\"true\"><svg"),
        "{trigger}"
    );
}

#[test]
fn checked_values_fold_by_strategy_and_render_removable_tags() {
    let checkable = state().checkable();
    let store = json!({"region": ["asia"]});
    let all = render(
        store.clone(),
        BTreeMap::new(),
        TreeSelect::make("region", &checkable),
    );
    assert!(all.contains("value=\"asia,cn,jp\""), "{all}");
    assert!(all.contains("data-livecell-value=\"array\""), "{all}");

    let parent = render(
        store.clone(),
        BTreeMap::new(),
        TreeSelect::make("region", &checkable).show_checked_strategy(ShowChecked::Parent),
    );
    assert!(parent.contains("value=\"asia\""), "{parent}");
    assert!(parent.contains("aria-label=\"Remove Asia\""), "{parent}");
    assert!(
        parent.contains("data-livecell-click=\"$tree.regions.$check\""),
        "{parent}"
    );

    let child = render(
        store,
        BTreeMap::new(),
        TreeSelect::make("region", &checkable).show_checked_strategy(ShowChecked::Child),
    );
    assert!(child.contains("value=\"cn,jp\""), "{child}");
}

#[test]
fn multiple_values_render_a_shared_tag_list_outside_the_combobox() {
    let html = strip_kx_anchors(&render(
        json!({"region": ["cn", "fr"]}),
        BTreeMap::new(),
        TreeSelect::make("region", &state().multiple().default_selected(["cn", "fr"])),
    ));
    let list = html.find("id=\"region-tags\"").expect("tag list");
    let trigger = html.find("role=\"combobox\"").expect("trigger");
    assert!(
        list < trigger,
        "已选项排在触发器之前，不嵌进 combobox：{html}"
    );
    assert!(html.contains("class=\"kxed-tag-list\""), "{html}");
    let china = &html[html.find("tree-select-tag:region:cn").expect("china tag")..];
    let china = &china[..china.find("</button>").expect("china remove key")];
    for part in [
        ">China",
        "<button",
        "type=\"button\"",
        "class=\"kxed-close-button kxed-tag-close\"",
        "aria-label=\"Remove China\"",
        "aria-hidden=\"true\" tabindex=\"-1\"",
        "data-livecell-click=\"$tree.regions.$select\"",
        "class=\"kxed-close-icon\"",
    ] {
        assert!(china.contains(part), "{part} in {china}");
    }
    assert!(
        html.contains("tree-select-tag:region:fr\">France")
            && !html[html.find("tree-select-tag:region:fr").expect("fr tag")..]
                .split("</span>")
                .next()
                .unwrap_or("")
                .contains("<button"),
        "禁用节点的已选项没有移除键：{html}"
    );
    assert!(
        html.contains("data-livecell-tag-remove=\"region-tags\""),
        "{html}"
    );
    assert!(!html.contains("kxed-tree-select-tag"), "{html}");

    let readonly = render(
        json!({"region": ["cn"]}),
        BTreeMap::new(),
        TreeSelect::make("region", &state().multiple()).readonly(),
    );
    assert!(
        readonly.contains("><!--kx:t-->China<!--/kx:t-->"),
        "{readonly}"
    );
    assert!(!readonly.contains("kxed-tag-close"), "{readonly}");
    assert!(!readonly.contains("data-livecell-tag-remove"), "{readonly}");
}

#[test]
fn disabled_and_readonly_fields_render_no_actions_and_no_panel() {
    for select in [
        TreeSelect::make("region", &state()).disabled(),
        TreeSelect::make("region", &state()).readonly(),
    ] {
        let html = render(json!({"region": "cn"}), BTreeMap::new(), select);
        assert!(!html.contains("data-livecell-click"), "{html}");
        assert!(!html.contains("role=\"tree\""), "{html}");
        assert!(
            strip_kx_anchors(&html).contains(">China<span class=\"kxed-combobox-chevron\""),
            "{html}"
        );
    }
    let html = render(
        json!({}),
        BTreeMap::new(),
        TreeSelect::make("region", &state()).disabled(),
    );
    assert!(html.contains("aria-disabled=\"true\""), "{html}");
}

#[test]
fn a_validation_error_marks_the_trigger_invalid() {
    let errors = BTreeMap::from([("region".to_string(), vec!["Region is required".to_string()])]);
    let html = render(
        json!({}),
        errors,
        TreeSelect::make("region", &state()).required(),
    );
    assert!(html.contains("kxed-field-invalid"), "{html}");
    assert!(html.contains("aria-describedby=\"region-error\""), "{html}");
    assert!(html.contains("Region is required"), "{html}");
}

#[test]
fn unknown_ids_are_rejected_by_the_tree_select_rule() {
    let single = TreeSelect::make("region", &state()).label("Region");
    assert!(validate(json!({"region": "cn"}), &single).is_empty());
    assert!(validate(json!({"region": ""}), &single).is_empty());
    let unknown = validate(json!({"region": "mars"}), &single);
    assert_eq!(unknown, [UNKNOWN]);
    assert_eq!(
        validate(json!({"region": ["cn", "jp"]}), &single),
        ["The Region field accepts only one option"]
    );

    let multiple = TreeSelect::make("region", &state().multiple()).label("Region");
    assert!(validate(json!({"region": ["cn", "de"]}), &multiple).is_empty());
    assert_eq!(
        validate(json!({"region": ["cn", "mars"]}), &multiple),
        [UNKNOWN]
    );
    assert_eq!(
        validate(json!({"region": [{"id": "cn"}]}), &multiple),
        [UNKNOWN]
    );
}

#[test]
fn unknown_stored_ids_are_not_displayed() {
    let html = render(
        json!({"region": ["cn", "mars"]}),
        BTreeMap::new(),
        TreeSelect::make("region", &state().multiple()),
    );
    assert!(html.contains("value=\"cn\""), "{html}");
    assert!(!html.contains("mars"), "{html}");
}
