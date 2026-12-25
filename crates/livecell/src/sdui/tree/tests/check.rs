use super::nodes;
use crate::sdui::tree::check::{strategy_values, toggle_check};
use crate::sdui::tree::index::TreeIndex;
use crate::sdui::{ShowChecked, TreeNode, conduct};
use std::collections::BTreeSet;

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

#[test]
fn checking_a_parent_checks_every_descendant() {
    let state = conduct(&nodes(), ["src".to_string()]);
    assert_eq!(state.checked, set(&["src", "bin", "cli", "lib"]));
    assert!(state.half.is_empty());
}

#[test]
fn a_fully_checked_level_checks_its_parent_and_a_partial_one_is_mixed() {
    let full = conduct(&nodes(), ["readme".to_string(), "guide".to_string()]);
    assert!(full.checked.contains("docs"));

    let partial = conduct(&nodes(), ["cli".to_string()]);
    assert_eq!(
        partial.checked,
        set(&["bin", "cli"]),
        "只有一个子节点的 bin 随之全选"
    );
    assert_eq!(partial.half, set(&["src"]));
}

#[test]
fn unknown_ids_are_dropped() {
    let state = conduct(&nodes(), ["ghost".to_string(), "lib".to_string()]);
    assert_eq!(state.checked, set(&["lib"]));
    assert_eq!(state.half, set(&["src"]));
}

#[test]
fn unchecking_a_child_unchecks_its_ancestors_and_keeps_siblings() {
    let index = TreeIndex::new(&nodes());
    let all = toggle_check(&index, &BTreeSet::new(), "src", false).expect("src is checkable");
    let next = toggle_check(&index, &all, "cli", false).expect("cli is checkable");
    assert_eq!(next, set(&["lib"]));
    let state = conduct(&nodes(), next);
    assert_eq!(state.half, set(&["src"]));
}

#[test]
fn disabled_nodes_are_neither_toggled_nor_conducted() {
    let tree = vec![TreeNode::new("root", "Root").children([
        TreeNode::new("open", "Open").leaf(),
        TreeNode::new("locked", "Locked").leaf().disabled(),
    ])];
    let index = TreeIndex::new(&tree);
    assert_eq!(
        toggle_check(&index, &BTreeSet::new(), "locked", false),
        None
    );
    let checked = toggle_check(&index, &BTreeSet::new(), "root", false).expect("root is checkable");
    assert_eq!(
        checked,
        set(&["open", "root"]),
        "禁用节点不参与向下传递，也不阻止父节点全选"
    );
}

#[test]
fn toggling_a_leaf_cannot_cross_a_disabled_parent() {
    for depth in 0..=8 {
        let leaf = TreeNode::new("leaf", "Leaf").leaf();
        let branch = (0..depth).fold(leaf, |child, level| {
            TreeNode::new(level.to_string(), "Branch").children([child])
        });
        let locked = TreeNode::new("locked", "Locked")
            .disabled()
            .children([branch]);
        let tree = [TreeNode::new("root", "Root").children([locked])];
        let index = TreeIndex::new(&tree);
        for mask in 0..4 {
            let current = ["root", "locked"]
                .into_iter()
                .enumerate()
                .filter(|(bit, _)| mask & (1 << bit) != 0)
                .map(|(_, id)| id.to_owned())
                .collect();
            let checked = toggle_check(&index, &current, "leaf", false).unwrap();
            assert!(checked.contains("leaf"));
            let cleared = toggle_check(&index, &checked, "leaf", false).unwrap();
            assert_eq!(cleared, current, "depth={depth} mask={mask}");
        }
    }
}

#[test]
fn every_fold_preserves_selection_across_disabled_branches() {
    for disabled in 0..32 {
        let node =
            |i: usize| TreeNode::new(i.to_string(), "node").disabled_if(disabled & (1 << i) != 0);
        let tree = [node(0).children([
            node(1).children([node(2).leaf(), node(3).leaf()]),
            node(4).leaf(),
        ])];
        let index = TreeIndex::new(&tree);
        for selected in 0..32 {
            let keys = (0..5)
                .filter(|i| selected & (1 << i) != 0)
                .map(|i| i.to_string());
            let state = conduct(&tree, keys);
            assert!(state.checked.is_disjoint(&state.half));
            for strategy in [ShowChecked::All, ShowChecked::Parent, ShowChecked::Child] {
                let values = strategy_values(&index, &state.checked, strategy);
                assert_eq!(
                    conduct(&tree, values),
                    state,
                    "{disabled} {selected} {strategy:?}"
                );
            }
        }
    }
}

#[test]
fn strict_mode_toggles_only_the_node_itself() {
    let index = TreeIndex::new(&nodes());
    let checked = toggle_check(&index, &BTreeSet::new(), "src", true).expect("src is checkable");
    assert_eq!(checked, set(&["src"]));
    assert_eq!(
        toggle_check(&index, &checked, "src", true),
        Some(BTreeSet::new())
    );
}

#[test]
fn show_checked_strategies_fold_the_same_set_differently() {
    let index = TreeIndex::new(&nodes());
    let checked = conduct(&nodes(), ["src".to_string(), "readme".to_string()]).checked;
    assert_eq!(
        strategy_values(&index, &checked, ShowChecked::All),
        ["readme", "src", "bin", "cli", "lib"]
    );
    assert_eq!(
        strategy_values(&index, &checked, ShowChecked::Parent),
        ["readme", "src"]
    );
    assert_eq!(
        strategy_values(&index, &checked, ShowChecked::Child),
        ["readme", "cli", "lib"]
    );
}

/// `dev` 下有禁用的 `bob`，`ops` 本身禁用而子节点 `carol` 可用，`qa` 两个子节点都可用。
fn org() -> Vec<TreeNode> {
    vec![
        TreeNode::new("org", "Org").children([
            TreeNode::new("dev", "Dev").children([
                TreeNode::new("alice", "Alice").leaf(),
                TreeNode::new("bob", "Bob").leaf().disabled(),
            ]),
            TreeNode::new("qa", "QA").children([
                TreeNode::new("dan", "Dan").leaf(),
                TreeNode::new("eve", "Eve").leaf(),
            ]),
            TreeNode::new("ops", "Ops")
                .disabled()
                .children([TreeNode::new("carol", "Carol").leaf()]),
        ]),
    ]
}

/// 按 All、Parent、Child 依次断言折叠结果，并确认折叠后的值经联动还原成同一组勾选。
fn assert_folds(keys: &[&str], all: &[&str], parent: &[&str], child: &[&str]) {
    let tree = org();
    let index = TreeIndex::new(&tree);
    let state = conduct(&tree, keys.iter().map(|id| id.to_string()));
    let strategies = [ShowChecked::All, ShowChecked::Parent, ShowChecked::Child];
    for (strategy, expected) in strategies.into_iter().zip([all, parent, child]) {
        let values = strategy_values(&index, &state.checked, strategy);
        assert_eq!(values, expected, "{keys:?} {strategy:?}");
        assert_eq!(conduct(&tree, values), state, "{keys:?} {strategy:?}");
    }
}

#[test]
fn half_checked_parents_stay_out_of_every_strategy() {
    let half = conduct(&org(), ["alice".to_string(), "dan".to_string()]);
    assert_eq!(half.half, set(&["org", "qa"]));
    assert_folds(
        &["alice", "dan"],
        &["dev", "alice", "dan"],
        &["dev", "dan"],
        &["alice", "dan"],
    );
}

#[test]
fn a_fully_checked_parent_ignores_disabled_children() {
    assert_folds(
        &["org"],
        &["org", "dev", "alice", "qa", "dan", "eve"],
        &["org"],
        &["alice", "dan", "eve"],
    );
}

#[test]
fn checked_disabled_nodes_and_children_of_disabled_parents_are_always_kept() {
    assert_folds(
        &["org", "bob", "carol"],
        &["org", "dev", "alice", "bob", "qa", "dan", "eve", "carol"],
        &["org", "bob", "carol"],
        &["alice", "bob", "dan", "eve", "carol"],
    );
}
