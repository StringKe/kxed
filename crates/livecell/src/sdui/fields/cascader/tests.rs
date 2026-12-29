use super::checked::{Checked, Mark};
use super::{Cascader, CascaderOption};
use crate::sdui::schema::{ClosureCtx, Validator};
use crate::sdui::{RenderOperation, SchemaComponentExt, ShowChecked, Size, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render_with(field: &Cascader, state: Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = field.render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

fn regions() -> Vec<CascaderOption> {
    vec![
        CascaderOption::new("zj", "Zhejiang").children([
            CascaderOption::new("hz", "Hangzhou"),
            CascaderOption::new("nb", "Ningbo"),
        ]),
        CascaderOption::new("js", "Jiangsu").children([
            CascaderOption::new("nj", "Nanjing"),
            CascaderOption::new("sz", "Suzhou").disabled(),
        ]),
        CascaderOption::new("sh", "Shanghai").lazy(),
    ]
}

fn region() -> Cascader {
    Cascader::make("region").options(regions())
}

fn resolved(options: Vec<CascaderOption>) -> Vec<super::tree::Node> {
    let ctx = ClosureCtx::empty();
    options.iter().map(|option| option.resolve(&ctx)).collect()
}

fn path(segments: &[&str]) -> Vec<String> {
    segments.iter().map(|segment| segment.to_string()).collect()
}

#[test]
fn single_values_must_be_enabled_leaf_paths_unless_change_on_select() {
    let field = region();
    assert!(
        Validator::new()
            .field(&field)
            .is_valid(&json!({"region": ["zj", "hz"]}))
    );
    assert!(Validator::new().field(&field).is_valid(&json!({})));
    let errors = Validator::new()
        .field(&field)
        .run(&json!({"region": ["zj"]}));
    assert_eq!(
        errors.get("region"),
        Some(&vec![
            "The region choice \"Zhejiang\" cannot be selected; choose again level by level"
                .to_string()
        ])
    );
    for invalid in [
        json!(["zj", "xx"]),
        json!(["js", "sz"]),
        json!(["sh"]),
        json!({"a": 1}),
    ] {
        assert!(
            !Validator::new()
                .field(&field)
                .is_valid(&json!({"region": invalid})),
            "{invalid}"
        );
    }
    let parents = region().change_on_select();
    assert!(
        Validator::new()
            .field(&parents)
            .is_valid(&json!({"region": ["zj"]}))
    );
    assert!(
        Validator::new()
            .field(&parents)
            .is_valid(&json!({"region": ["sh"]}))
    );
}

#[test]
fn multiple_values_accept_any_known_level_and_lazy_trees_use_the_path_check() {
    let field = region().multiple();
    assert!(
        Validator::new()
            .field(&field)
            .is_valid(&json!({"region": [["zj"], ["js", "nj"]]}))
    );
    assert!(
        !Validator::new()
            .field(&field)
            .is_valid(&json!({"region": [["zj"], ["xx"]]}))
    );
    assert!(
        !Validator::new()
            .field(&field)
            .is_valid(&json!({"region": "zj"}))
    );

    let lazy = Cascader::make("region")
        .options([CascaderOption::new("sh", "Shanghai").lazy()])
        .validate_path_with(|path, _| path.first().is_some_and(|first| first == "sh"));
    assert!(
        Validator::new()
            .field(&lazy)
            .is_valid(&json!({"region": ["sh", "pd"]}))
    );
    assert!(
        !Validator::new()
            .field(&lazy)
            .is_valid(&json!({"region": ["bj"]}))
    );
}

#[test]
fn checked_strategy_collapses_full_parents_or_keeps_only_terminals() {
    let roots = resolved(regions());
    let zj = path(&["zj"]);
    let empty = Checked::new(&roots, &[]);
    assert_eq!(empty.toggled(&zj, ShowChecked::Parent), vec![zj.clone()]);
    assert_eq!(
        empty.toggled(&zj, ShowChecked::Child),
        vec![path(&["zj", "hz"]), path(&["zj", "nb"])]
    );
    assert_eq!(
        empty.toggled(&zj, ShowChecked::All),
        vec![zj.clone(), path(&["zj", "hz"]), path(&["zj", "nb"])]
    );

    let one = Checked::new(&roots, &[path(&["zj", "hz"])]);
    assert_eq!(one.mark(&zj), Mark::Mixed);
    assert_eq!(
        one.toggled(&path(&["zj", "nb"]), ShowChecked::Parent),
        vec![zj.clone()]
    );
    let full = Checked::new(&roots, std::slice::from_ref(&zj));
    assert_eq!(full.mark(&zj), Mark::Checked);
    assert_eq!(
        full.toggled(&zj, ShowChecked::Parent),
        Vec::<Vec<String>>::new()
    );
}

#[test]
fn toggling_a_parent_skips_disabled_children() {
    let roots = resolved(regions());
    let js = path(&["js"]);
    let empty = Checked::new(&roots, &[]);
    assert_eq!(empty.toggled(&js, ShowChecked::Parent), vec![js.clone()]);
    assert_eq!(
        empty.toggled(&js, ShowChecked::Child),
        vec![path(&["js", "nj"])]
    );
    let full = Checked::new(&roots, std::slice::from_ref(&js));
    assert_eq!(full.mark(&js), Mark::Checked);
    assert_eq!(full.mark(&path(&["js", "sz"])), Mark::Unchecked);
    assert_eq!(
        empty.toggled(&path(&["js", "sz"]), ShowChecked::Parent),
        Vec::<Vec<String>>::new()
    );
}

#[test]
fn paths_outside_the_loaded_tree_survive_toggles() {
    let roots = resolved(regions());
    let pending = path(&["sh", "pd"]);
    let checked = Checked::new(&roots, std::slice::from_ref(&pending));
    assert_eq!(
        checked.toggled(&path(&["zj"]), ShowChecked::Parent),
        vec![path(&["zj"]), pending]
    );
}

#[test]
fn trigger_is_a_combobox_and_columns_follow_the_active_path() {
    let html = render_with(&region(), json!({"region": ["zj", "hz"]}));
    assert!(html.contains("role=\"combobox\""), "{html}");
    assert!(html.contains("aria-controls=\"region-popup\""), "{html}");
    assert!(html.contains("aria-haspopup=\"listbox\""), "{html}");
    assert!(html.contains("data-livecell-cascader=\"region\""), "{html}");
    assert!(html.contains("Zhejiang / Hangzhou"), "{html}");
    assert!(html.contains("id=\"region-popup-0\""), "{html}");
    assert!(html.contains("id=\"region-popup-1\""), "{html}");
    assert!(html.contains("aria-label=\"Level 1\""), "{html}");
    assert!(html.contains("aria-label=\"Zhejiang\""), "{html}");
    assert!(html.contains("data-kxed-expand"), "{html}");
    assert!(
        html.contains("data-kxed-pick=\"[&quot;zj&quot;,&quot;hz&quot;]\""),
        "{html}"
    );
    assert!(html.contains("aria-selected=\"true\""), "{html}");

    let navigated = render_with(
        &region(),
        json!({"region": ["zj", "hz"], "region:active": ["js"]}),
    );
    assert!(navigated.contains(">Nanjing<"), "{navigated}");
    assert!(!navigated.contains(">Ningbo<"), "{navigated}");
    assert!(navigated.contains("aria-disabled=\"true\""), "{navigated}");

    let pending = render_with(&region(), json!({"region:active": ["sh"]}));
    assert!(pending.contains("data-kxed-say=\"\""), "{pending}");
}

#[test]
fn branches_announce_their_children_and_expansion() {
    let html = render_with(&region(), json!({"region": ["zj", "hz"]}));
    let named = |label: &str| {
        html.split("<li")
            .filter(|item| item.contains(&format!("role=\"img\" aria-label=\"{label}\"")))
            .count()
    };
    assert_eq!(named("Sub-options expanded"), 1, "{html}");
    assert_eq!(named("Has sub-options"), 2, "{html}");
}

#[test]
fn only_expanded_parents_join_the_trail() {
    let html = render_with(&region(), json!({"region": ["zj", "hz"]}));
    let trail: Vec<_> = html
        .split("<li")
        .filter(|item| item.contains("data-kxed-expanded"))
        .collect();
    assert_eq!(trail.len(), 1, "{html}");
    assert!(trail[0].contains(">Zhejiang<"), "{html}");
}

#[test]
fn display_can_show_only_the_last_level() {
    let html = render_with(
        &region().display_last_level(),
        json!({"region": ["zj", "hz"]}),
    );
    assert!(
        html.contains("<span><!--kx:t-->Hangzhou<!--/kx:t--></span>"),
        "{html}"
    );
    assert!(!html.contains("Zhejiang / Hangzhou"), "{html}");
}

#[test]
fn multiple_mode_marks_options_and_carries_the_next_value() {
    let field = region()
        .multiple()
        .show_checked_strategy(ShowChecked::Child);
    let html = render_with(
        &field,
        json!({"region": [["zj", "hz"]], "region:active": ["zj"]}),
    );
    assert!(html.contains("aria-multiselectable=\"true\""), "{html}");
    assert!(html.contains("aria-checked=\"mixed\""), "{html}");
    assert!(html.contains("aria-checked=\"true\""), "{html}");
    assert!(html.contains("data-kxed-check="), "{html}");
    let all = "[[&quot;zj&quot;,&quot;hz&quot;],[&quot;zj&quot;,&quot;nb&quot;]]";
    assert!(html.contains(all), "{html}");
    assert!(html.contains("kxed-tag"), "{html}");
    assert!(
        html.contains("aria-label=\"Remove Zhejiang / Hangzhou\""),
        "{html}"
    );
}

#[test]
fn tags_show_the_value_folded_by_the_strategy() {
    let stored = json!({"region": [["zj", "hz"], ["zj", "nb"]]});
    let parent = render_with(&region().multiple(), stored.clone());
    assert!(parent.contains("cascader-tag:region:zj\""), "{parent}");
    assert!(!parent.contains("cascader-tag:region:zj/hz"), "{parent}");
    for part in [
        "id=\"region-tags\"",
        "class=\"kxed-tag-list\"",
        "class=\"kxed-close-button kxed-tag-close\"",
        "aria-hidden=\"true\" tabindex=\"-1\"",
        "class=\"kxed-close-icon\"",
        "data-livecell-tag-remove=\"region-tags\"",
    ] {
        assert!(parent.contains(part), "{part} in {parent}");
    }
    let all = render_with(
        &region().multiple().show_checked_strategy(ShowChecked::All),
        stored,
    );
    for tag in ["zj\"", "zj/hz\"", "zj/nb\""] {
        assert!(all.contains(&format!("cascader-tag:region:{tag}")), "{all}");
    }
}

#[test]
fn search_matches_the_full_path_label() {
    let field = region().searchable();
    let html = render_with(&field, json!({"region:search": "zhe han"}));
    assert!(!html.contains("Zhejiang / Hangzhou<"), "{html}");
    let html = render_with(&field, json!({"region:search": "jiang / hang"}));
    assert!(html.contains(">Zhejiang / Hangzhou<"), "{html}");
    assert!(!html.contains(">Jiangsu / Nanjing<"), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:region:search\""),
        "{html}"
    );
    assert!(html.contains("aria-autocomplete=\"list\""), "{html}");
    assert!(html.contains("id=\"region-popup-input\""), "{html}");
    assert!(html.contains("x-on:keydown.down.prevent="), "{html}");
    let plain = render_with(&region(), json!({}));
    assert!(plain.contains("x-on:keydown.down="), "{plain}");
    assert!(html.contains("aria-label=\"Search Region\""), "{html}");
    let none = render_with(&field, json!({"region:search": "nowhere"}));
    assert!(none.contains("No options"), "{none}");
}

#[test]
fn disabled_readonly_and_size_reach_the_markup() {
    for field in [region().disabled(), region().readonly()] {
        let html = render_with(&field, json!({"region": ["zj", "hz"]}));
        assert!(html.contains("aria-expanded=\"false\""), "{html}");
        assert!(!html.contains("data-livecell-cascader"), "{html}");
        assert!(!html.contains("role=\"listbox\""), "{html}");
    }
    let readonly = render_with(&region().readonly(), json!({}));
    assert!(readonly.contains("aria-readonly=\"true\""), "{readonly}");
    let html = render_with(&region().size(Size::Xs).error("bad"), json!({}));
    assert!(html.contains("data-kxed-size=\"xs\""), "{html}");
    assert!(html.contains("aria-invalid=\"true\""), "{html}");
}
