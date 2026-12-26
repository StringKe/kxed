//! 服务端按稳定唯一标识（`id`、`data-livecell-key`、`data-kx-key`）的 HTML 最小区域增量 Diff。
//! 对未变子树按原始字节切片 O(1) 跳过，只输出变化区域的区域补丁；标识缺失、重复或无法安全定位时返回 `None`。

mod parse;
#[cfg(test)]
mod tests;

use self::parse::{ParsedTree, parse_tree};
use crate::PatchOp;
use std::collections::{HashMap, HashSet};

/// 对比新旧页面 HTML，生成按稳定唯一标识定位的最小增量 `PatchOp` 列表。
/// `Some(vec![])` 表示画面完全一致，`None` 表示变化冒泡至页面根须回退 `Effect::Morph`。
pub(in crate::runtime) fn diff_html_regions(
    old_html: &str,
    new_html: &str,
) -> Option<Vec<PatchOp>> {
    if old_html == new_html {
        return Some(Vec::new());
    }
    let old_tree = parse_tree(old_html)?;
    let new_tree = parse_tree(new_html)?;
    let mut ops = Vec::new();
    if diff_node(
        &old_tree,
        old_tree.root,
        &new_tree,
        new_tree.root,
        true,
        &mut ops,
    ) {
        Some(ops)
    } else {
        None
    }
}

fn diff_node(
    old_tree: &ParsedTree<'_>,
    old_idx: usize,
    new_tree: &ParsedTree<'_>,
    new_idx: usize,
    is_root: bool,
    ops: &mut Vec<PatchOp>,
) -> bool {
    let old_slice = old_tree.slice(old_idx);
    let new_slice = new_tree.slice(new_idx);
    if old_slice == new_slice {
        return true;
    }

    let old_node = &old_tree.nodes[old_idx];
    let new_node = &new_tree.nodes[new_idx];

    let same_open = old_tree.open_tag(old_idx) == new_tree.open_tag(new_idx);
    let same_inter_text = same_open && inter_child_text_equal(old_tree, old_idx, new_tree, new_idx);
    if !same_open || !same_inter_text {
        return emit_self_patch(old_tree, old_idx, new_tree, new_idx, is_root, ops);
    }

    let old_children = &old_node.children;
    let new_children = &new_node.children;

    if old_children.len() == new_children.len() {
        let mut child_ops = Vec::new();
        let mut all_ok = true;
        for (&oc, &nc) in old_children.iter().zip(new_children.iter()) {
            if !diff_node(old_tree, oc, new_tree, nc, false, &mut child_ops) {
                all_ok = false;
                break;
            }
        }
        if all_ok {
            ops.extend(child_ops);
            return true;
        }
    }

    if let (Some(old_parent_ref), Some(new_parent_ref)) =
        (old_tree.unique_ref(old_idx), new_tree.unique_ref(new_idx))
        && old_parent_ref == new_parent_ref
    {
        let mut keyed_ops = Vec::new();
        if diff_keyed_children(
            old_tree,
            old_children,
            new_tree,
            new_children,
            old_parent_ref,
            &mut keyed_ops,
        ) {
            ops.extend(keyed_ops);
            return true;
        }
    }

    emit_self_patch(old_tree, old_idx, new_tree, new_idx, is_root, ops)
}

fn emit_self_patch(
    old_tree: &ParsedTree<'_>,
    old_idx: usize,
    new_tree: &ParsedTree<'_>,
    new_idx: usize,
    is_root: bool,
    ops: &mut Vec<PatchOp>,
) -> bool {
    if is_root {
        return false;
    }
    let (Some(old_ref), Some(new_ref)) =
        (old_tree.unique_ref(old_idx), new_tree.unique_ref(new_idx))
    else {
        return false;
    };
    if old_ref != new_ref {
        return false;
    }
    ops.push(PatchOp::RegionPatch {
        target: old_ref.to_owned(),
        html: new_tree.slice(new_idx).to_owned(),
    });
    true
}

fn inter_child_text_equal(
    old_tree: &ParsedTree<'_>,
    old_idx: usize,
    new_tree: &ParsedTree<'_>,
    new_idx: usize,
) -> bool {
    let old_node = &old_tree.nodes[old_idx];
    let new_node = &new_tree.nodes[new_idx];
    if old_node.children.len() != new_node.children.len() {
        return gaps_are_whitespace(old_tree, old_idx) && gaps_are_whitespace(new_tree, new_idx);
    }
    let mut o_cur = old_node.open_end;
    let mut n_cur = new_node.open_end;
    for (&oc, &nc) in old_node.children.iter().zip(new_node.children.iter()) {
        let on = &old_tree.nodes[oc];
        let nn = &new_tree.nodes[nc];
        if old_tree.html[o_cur..on.raw_start] != new_tree.html[n_cur..nn.raw_start] {
            return false;
        }
        o_cur = on.raw_end;
        n_cur = nn.raw_end;
    }
    old_tree.html[o_cur..old_node.close_start] == new_tree.html[n_cur..new_node.close_start]
}

fn gaps_are_whitespace(tree: &ParsedTree<'_>, idx: usize) -> bool {
    let node = &tree.nodes[idx];
    let mut cur = node.open_end;
    for &c in &node.children {
        let cn = &tree.nodes[c];
        if !tree.html[cur..cn.raw_start].trim().is_empty() {
            return false;
        }
        cur = cn.raw_end;
    }
    tree.html[cur..node.close_start].trim().is_empty()
}

fn diff_keyed_children(
    old_tree: &ParsedTree<'_>,
    old_children: &[usize],
    new_tree: &ParsedTree<'_>,
    new_children: &[usize],
    parent_ref: &str,
    ops: &mut Vec<PatchOp>,
) -> bool {
    let mut prefix = 0;
    while prefix < old_children.len()
        && prefix < new_children.len()
        && old_tree.slice(old_children[prefix]) == new_tree.slice(new_children[prefix])
    {
        prefix += 1;
    }
    let mut old_end = old_children.len();
    let mut new_end = new_children.len();
    while old_end > prefix
        && new_end > prefix
        && old_tree.slice(old_children[old_end - 1]) == new_tree.slice(new_children[new_end - 1])
    {
        old_end -= 1;
        new_end -= 1;
    }

    while prefix < old_end
        && prefix < new_end
        && old_tree.unique_ref(old_children[prefix]).is_none()
        && new_tree.unique_ref(new_children[prefix]).is_none()
    {
        if !diff_node(
            old_tree,
            old_children[prefix],
            new_tree,
            new_children[prefix],
            false,
            ops,
        ) {
            return false;
        }
        prefix += 1;
    }

    let old_mid = &old_children[prefix..old_end];
    let new_mid = &new_children[prefix..new_end];

    let tail_anchor: Option<&str> = if new_end < new_children.len() {
        let Some(anchor) = new_tree.unique_ref(new_children[new_end]) else {
            return false;
        };
        if old_tree.unique_ref(old_children[old_end]) != Some(anchor) {
            return false;
        }
        Some(anchor)
    } else {
        None
    };

    let mut old_by_ref: HashMap<&str, usize> = HashMap::with_capacity(old_mid.len());
    let mut old_order: Vec<&str> = Vec::with_capacity(old_mid.len());
    for &oc in old_mid {
        let Some(r) = old_tree.unique_ref(oc) else {
            return false;
        };
        old_by_ref.insert(r, oc);
        old_order.push(r);
    }

    let mut new_refs: HashSet<&str> = HashSet::with_capacity(new_mid.len());
    let mut new_order: Vec<(&str, usize)> = Vec::with_capacity(new_mid.len());
    for &nc in new_mid {
        let Some(r) = new_tree.unique_ref(nc) else {
            return false;
        };
        new_refs.insert(r);
        new_order.push((r, nc));
    }

    for &r in &old_order {
        if !new_refs.contains(r) {
            ops.push(PatchOp::RegionRemove {
                target: r.to_owned(),
            });
        }
    }

    let surviving_old: Vec<&str> = old_order
        .iter()
        .copied()
        .filter(|r| new_refs.contains(r))
        .collect();
    let mut surviving_pos: HashMap<&str, usize> = HashMap::with_capacity(surviving_old.len());
    for (pos, &r) in surviving_old.iter().enumerate() {
        surviving_pos.insert(r, pos);
    }

    let mut needs_move = false;
    let mut last_pos: Option<usize> = None;
    for &(r, _) in &new_order {
        if let Some(&pos) = surviving_pos.get(r) {
            if last_pos.is_some_and(|prev| pos < prev) {
                needs_move = true;
                break;
            }
            last_pos = Some(pos);
        }
    }

    if !needs_move {
        for (idx, &(r, nc)) in new_order.iter().enumerate() {
            if !old_by_ref.contains_key(r) {
                let anchor = new_order[idx + 1..]
                    .iter()
                    .find(|&&(nr, _)| old_by_ref.contains_key(nr))
                    .map(|&(nr, _)| nr)
                    .or(tail_anchor);
                ops.push(PatchOp::RegionInsert {
                    parent: parent_ref.to_owned(),
                    before: anchor.map(str::to_owned),
                    html: new_tree.slice(nc).to_owned(),
                });
            }
        }
    } else {
        let mut next_anchor: Option<&str> = tail_anchor;
        for &(r, nc) in new_order.iter().rev() {
            if old_by_ref.contains_key(r) {
                ops.push(PatchOp::RegionMove {
                    parent: parent_ref.to_owned(),
                    target: r.to_owned(),
                    before: next_anchor.map(str::to_owned),
                });
            } else {
                ops.push(PatchOp::RegionInsert {
                    parent: parent_ref.to_owned(),
                    before: next_anchor.map(str::to_owned),
                    html: new_tree.slice(nc).to_owned(),
                });
            }
            next_anchor = Some(r);
        }
    }

    for &(r, nc) in &new_order {
        if let Some(&oc) = old_by_ref.get(r)
            && !diff_node(old_tree, oc, new_tree, nc, false, ops)
        {
            return false;
        }
    }

    true
}
