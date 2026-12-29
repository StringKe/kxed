use super::{item_tag, nodes, render_with};
use crate::sdui::{PreEscaped, Tree, TreeNode, TreeState};
use serde_json::json;

#[test]
fn only_expanded_branches_are_rendered_with_tree_roles() {
    let state = TreeState::new("files", nodes()).default_expanded(["src"]);
    let html = render_with(json!({}), Tree::make(&state).label("Files"));

    assert!(html.contains("role=\"tree\""), "{html}");
    assert!(html.contains("aria-label=\"Files\""), "{html}");
    assert!(
        html.contains("data-livecell-tree=\"$tree.files\""),
        "{html}"
    );
    assert!(html.contains("role=\"group\""), "{html}");
    assert!(
        !html.contains("data-kxed-tree-id=\"readme\""),
        "折叠的 docs 不输出子树\n{html}"
    );
    assert!(
        !html.contains("data-kxed-tree-id=\"cli\""),
        "bin 没展开\n{html}"
    );

    let src = item_tag(&html, "src");
    assert!(src.contains("role=\"treeitem\""), "{src}");
    assert!(src.contains("aria-expanded=\"true\""), "{src}");
    assert!(
        src.contains("aria-level=\"1\"")
            && src.contains("aria-posinset=\"2\"")
            && src.contains("aria-setsize=\"2\""),
        "{src}"
    );
    assert!(item_tag(&html, "docs").contains("aria-expanded=\"false\""));
    let lib = item_tag(&html, "lib");
    assert!(lib.contains("aria-level=\"2\""), "{lib}");
    assert!(
        !lib.contains("aria-expanded"),
        "叶子不带 aria-expanded\n{lib}"
    );
    assert!(lib.contains("aria-selected=\"false\""), "{lib}");
}

#[test]
fn exactly_one_item_is_in_the_tab_order_and_it_follows_the_selection() {
    let state = TreeState::new("files", nodes())
        .default_expanded(["src"])
        .default_selected(["lib"]);
    let html = render_with(json!({}), Tree::make(&state));
    assert_eq!(html.matches("tabindex=\"0\"").count(), 1, "{html}");
    assert!(item_tag(&html, "lib").contains("tabindex=\"0\""), "{html}");
    assert!(
        item_tag(&html, "lib").contains("aria-selected=\"true\""),
        "{html}"
    );
    assert!(
        item_tag(&html, "docs").contains("tabindex=\"-1\""),
        "{html}"
    );

    let hidden = TreeState::new("files", nodes()).default_selected(["cli"]);
    let html = render_with(json!({}), Tree::make(&hidden));
    assert!(
        html.contains("aria-label=\"files\""),
        "未传 label 时补默认 aria-label\n{html}"
    );
    assert!(
        item_tag(&html, "docs").contains("tabindex=\"0\""),
        "选中节点不在页面上时落到第一个根节点\n{html}"
    );
}

#[test]
fn rows_carry_structured_actions_instead_of_new_values() {
    let state = TreeState::new("files", nodes()).checkable().draggable();
    let html = render_with(json!({}), Tree::make(&state));
    assert!(
        html.contains("data-livecell-click=\"$tree.files.$toggle\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-click=\"$tree.files.$check\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-click=\"$tree.files.$select\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-params=\"[&quot;docs&quot;]\""),
        "{html}"
    );
    assert!(html.contains("data-kxed-tree-draggable=\"true\""), "{html}");
    assert!(
        item_tag(&html, "docs").contains("draggable=\"true\""),
        "{html}"
    );
    assert!(html.contains("aria-multiselectable=\"true\""), "{html}");
}

#[test]
fn draggable_rows_offer_a_move_menu_that_names_the_node_and_explains_dead_ends() {
    let state = TreeState::new("files", nodes())
        .draggable()
        .default_expanded(["src"]);
    let html = render_with(json!({}), Tree::make(&state));

    assert_eq!(html.matches("aria-haspopup=\"menu\"").count(), 4, "{html}");
    let src = item_tag(&html, "src");
    assert!(src.contains("aria-label=\"Src\""), "{src}");
    // src 上移放到 docs 之前，bin 移到上一级放到 src 之后，lib 移入 bin。
    for (target, position) in [("docs", "before"), ("src", "after"), ("bin", "inside")] {
        let choice =
            format!("data-kxed-tree-target=\"{target}\" data-kxed-tree-position=\"{position}\"");
        assert!(html.contains(&choice), "{choice}\n{html}");
    }
    for reason in [
        "Already first",
        "Already last",
        "Already at the top level",
        "No previous sibling",
    ] {
        assert!(html.contains(reason), "{reason}\n{html}");
    }

    let fixed = TreeState::new("files", nodes());
    let html = render_with(json!({}), Tree::make(&fixed));
    assert!(!html.contains("aria-haspopup=\"menu\""), "{html}");
}

#[test]
fn checked_state_renders_aria_checked_with_mixed_parents() {
    let state = TreeState::new("files", nodes())
        .checkable()
        .default_expand_all()
        .default_checked(["readme"]);
    let html = render_with(json!({}), Tree::make(&state));
    assert!(
        item_tag(&html, "readme").contains("aria-checked=\"true\""),
        "{html}"
    );
    assert!(
        item_tag(&html, "docs").contains("aria-checked=\"mixed\""),
        "{html}"
    );
    assert!(
        item_tag(&html, "src").contains("aria-checked=\"false\""),
        "{html}"
    );
    assert!(html.contains("data-state=\"mixed\""), "{html}");
}

#[test]
fn disabled_nodes_are_announced_and_carry_no_select_or_check_action() {
    let tree = vec![
        TreeNode::new("a", "A").disabled().leaf(),
        TreeNode::new("b", "B").leaf(),
    ];
    let state = TreeState::new("t", tree).checkable();
    let html = render_with(json!({}), Tree::make(&state));
    let disabled = item_tag(&html, "a");
    assert!(disabled.contains("aria-disabled=\"true\""), "{disabled}");
    assert_eq!(
        html.matches("data-livecell-click=\"$tree.t.$check\"")
            .count(),
        1,
        "{html}"
    );
}

#[test]
fn search_keeps_matches_and_ancestors_and_highlights_the_hit() {
    let state = TreeState::new("files", nodes());
    let html = render_with(
        json!({"$tree": {"files": {"search": "CLI"}}}),
        Tree::make(&state).searchable().with_lines(),
    );
    assert!(html.contains("kxed-tree-show-line"), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:$tree.files.search\""),
        "{html}"
    );
    assert!(html.contains("value=\"CLI\""), "{html}");
    assert!(
        item_tag(&html, "src").contains("aria-expanded=\"true\""),
        "命中节点的祖先自动展开\n{html}"
    );
    assert!(
        item_tag(&html, "bin").contains("aria-expanded=\"true\""),
        "{html}"
    );
    assert!(
        item_tag(&html, "cli").contains("data-kxed-tree-match=\"true\""),
        "{html}"
    );
    assert!(html.contains("<mark class=\"kxed-tree-mark\""), "{html}");
    assert!(
        html.contains("<!--kx:t-->cli<!--/kx:t--></mark>.rs"),
        "{html}"
    );
    assert!(!html.contains("data-kxed-tree-id=\"docs\""), "{html}");
    assert!(!html.contains("data-kxed-tree-id=\"lib\""), "{html}");

    let none = render_with(
        json!({"$tree": {"files": {"search": "zzz"}}}),
        Tree::make(&state).no_match_message("Nothing"),
    );
    assert!(none.contains("data-kxed-say=\"\""), "{none}");
    assert!(
        none.contains("<!--kx:t-->Nothing<!--/kx:t--></p>"),
        "{none}"
    );
    assert!(!none.contains("role=\"tree\""), "{none}");
}

#[test]
fn a_remounted_instance_reads_its_sets_back_from_the_store() {
    let state = TreeState::new("files", nodes()).checkable();
    let store = json!({"$tree": {"files": {"expanded": ["docs", "ghost"], "checked": ["docs"], "selected": ["guide"]}}});
    let html = render_with(store, Tree::make(&state));
    assert!(
        item_tag(&html, "docs").contains("aria-expanded=\"true\""),
        "{html}"
    );
    assert!(
        item_tag(&html, "guide").contains("aria-checked=\"true\""),
        "勾选从父节点向下传递\n{html}"
    );
    assert!(
        item_tag(&html, "guide").contains("aria-selected=\"true\""),
        "{html}"
    );
    assert!(
        item_tag(&html, "guide").contains("tabindex=\"0\""),
        "{html}"
    );
}

#[test]
fn lazy_nodes_render_collapsed_with_a_toggle_and_icons_go_into_their_slot() {
    let tree = vec![
        TreeNode::new("remote", "Remote")
            .lazy()
            .icon(PreEscaped("<svg data-icon=\"folder\"></svg>")),
    ];
    let html = render_with(json!({}), Tree::make(&TreeState::new("t", tree)));
    assert!(
        item_tag(&html, "remote").contains("aria-expanded=\"false\""),
        "{html}"
    );
    assert!(html.contains("data-state=\"closed\""), "{html}");
    assert!(html.contains("<span class=\"kxed-tree-icon\""), "{html}");
    assert!(
        html.contains("<!--kx:t--><svg data-icon=\"folder\"></svg><!--/kx:t--></span>"),
        "{html}"
    );

    let empty = render_with(
        json!({}),
        Tree::make(&TreeState::new("t", [])).empty_message("Nothing here"),
    );
    assert!(
        empty.contains("<!--kx:t-->Nothing here<!--/kx:t--></p>")
            && empty.contains("data-kxed-say=\"\""),
        "{empty}"
    );
}
