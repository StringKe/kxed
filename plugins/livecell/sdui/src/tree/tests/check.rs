use super::nodes;
use crate::tree::check::{strategy_values, toggle_check};
use crate::tree::index::TreeIndex;
use crate::{conduct, ShowChecked, TreeNode};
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
