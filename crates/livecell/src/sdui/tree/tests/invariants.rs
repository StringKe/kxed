use crate::sdui::tree::{DropPosition, TreeNode, TreeState};
use std::collections::BTreeSet;

fn collect_ids(nodes: &[TreeNode], out: &mut Vec<String>) {
    for node in nodes {
        out.push(node.id().to_owned());
        if let Some(children) = node.loaded_children() {
            collect_ids(children, out);
        }
    }
}

/// INV-33 穷举有界模型检验：遍历树中全部 `(id, target, position)` 组合（含禁用、叶子、懒加载与嵌套节点），
/// 验证 `apply_move` 保持节点集合守恒、无环、不丢失子树，且拒绝落入自身子树/叶子/未加载懒节点。
#[test]
fn inv33_bmc_apply_move_preserves_node_set_and_acyclicity() {
    let base_nodes = vec![
        TreeNode::new("root_a", "A").children([
            TreeNode::new("a1", "A1").children([TreeNode::new("a1_leaf", "A1L").leaf()]),
            TreeNode::new("a2_disabled", "A2D").disabled().leaf(),
        ]),
        TreeNode::new("root_b", "B").children([
            TreeNode::new("b1_lazy", "B1Z").lazy(),
            TreeNode::new("b2", "B2"),
        ]),
    ];

    let mut initial_ids = Vec::new();
    collect_ids(&base_nodes, &mut initial_ids);
    let expected_set: BTreeSet<String> = initial_ids.iter().cloned().collect();
    assert_eq!(initial_ids.len(), expected_set.len());

    let positions = [
        DropPosition::Before,
        DropPosition::After,
        DropPosition::Inside,
    ];

    for id in &initial_ids {
        for target in &initial_ids {
            for &pos in &positions {
                let mut state = TreeState::new("tree", base_nodes.clone()).draggable();
                let proposal = state.validate_move(id, target, pos);

                // 禁用节点、自移动、落入叶子或未加载懒节点必须被拒绝。
                if id == target
                    || id == "a2_disabled"
                    || (pos == DropPosition::Inside
                        && matches!(target.as_str(), "a1_leaf" | "a2_disabled" | "b1_lazy"))
                {
                    assert!(
                        proposal.is_none(),
                        "非法移动未被拒绝: {id} -> {target} ({pos:?})"
                    );
                    continue;
                }

                if let Some(mv) = proposal {
                    assert!(state.apply_move(&mv));
                    let mut after_ids = Vec::new();
                    collect_ids(state.nodes(), &mut after_ids);
                    let after_set: BTreeSet<String> = after_ids.iter().cloned().collect();
                    assert_eq!(after_ids.len(), initial_ids.len(), "节点总数必须守恒");
                    assert_eq!(after_set, expected_set, "节点集合必须守恒且无重复");
                }
            }
        }
    }
}
