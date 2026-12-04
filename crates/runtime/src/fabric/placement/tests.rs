use super::*;

fn node(id: u128) -> NodeId {
    NodeId(id)
}

#[test]
fn key_digest_is_deterministic() {
    assert_eq!(key_digest("resident", "abc"), key_digest("resident", "abc"));
}

#[test]
fn key_digest_length_prefix_avoids_concatenation_ambiguity() {
    assert_ne!(key_digest("ab", "cd"), key_digest("a", "bcd"));
}

#[test]
fn view_digest_is_order_independent() {
    let ascending = [(node(1), 1), (node(2), 1), (node(3), 1)];
    let shuffled = [(node(3), 1), (node(1), 1), (node(2), 1)];
    assert_eq!(view_digest(&ascending), view_digest(&shuffled));
}

#[test]
fn view_digest_changes_with_membership() {
    let a = [(node(1), 1), (node(2), 1)];
    let b = [(node(1), 1), (node(3), 1)];
    assert_ne!(view_digest(&a), view_digest(&b));
}

#[test]
fn view_digest_changes_with_generation_but_node_set_is_unchanged() {
    let a = [(node(1), 1), (node(2), 1)];
    let b = [(node(1), 2), (node(2), 1)];
    assert_ne!(view_digest(&a), view_digest(&b));
}

#[test]
fn hrw_winner_is_order_independent() {
    let key = key_digest("resident", "room-1");
    let ascending = [node(10), node(20), node(30)];
    let shuffled = [node(30), node(10), node(20)];
    assert_eq!(hrw_winner(key, &ascending), hrw_winner(key, &shuffled));
}

#[test]
fn hrw_winner_empty_candidates_is_none() {
    assert_eq!(hrw_winner(key_digest("resident", "x"), &[]), None);
}

#[test]
fn hrw_winner_tie_break_prefers_smaller_node_id() {
    // 直接测比较器：真实哈希制造分数相同的输入不可控，比较器本身才是 tie-break 合同。
    assert!(better((node(1), 42), (node(2), 42)));
    assert!(!better((node(2), 42), (node(1), 42)));
    assert!(better((node(1), 43), (node(2), 42)));
}

#[test]
fn hrw_winner_rebalances_roughly_one_over_n_on_join() {
    let base: Vec<NodeId> = (0..16).map(node).collect();
    let mut extended = base.clone();
    extended.push(node(16));
    let keys: Vec<[u8; 16]> = (0..4000)
        .map(|i| key_digest("resident", &format!("room-{i}")))
        .collect();
    let moved = keys
        .iter()
        .filter(|&&key| hrw_winner(key, &base) != hrw_winner(key, &extended))
        .count();
    let fraction = moved as f64 / keys.len() as f64;
    let expected = 1.0 / 17.0;
    assert!(
        (fraction - expected).abs() < 0.03,
        "moved fraction {fraction} too far from expected {expected}"
    );
}

#[test]
fn pinned_tag_is_deterministic() {
    assert_eq!(pinned_tag(node(1), 5), pinned_tag(node(1), 5));
}

#[test]
fn pinned_tag_differs_across_incarnations() {
    assert_ne!(pinned_tag(node(1), 5), pinned_tag(node(1), 6));
    assert_ne!(pinned_tag(node(1), 5), pinned_tag(node(2), 5));
}

fn facts(id: u128, generation: u64, accepting: bool) -> MemberFacts {
    MemberFacts {
        node: node(id),
        generation,
        accepting,
        task_gates: TaskAdmissionGates::OPEN,
        capabilities: ProcessCapabilities::ALL,
        resident_hosting: true,
    }
}

#[test]
fn projection_digest_is_order_independent() {
    let a = [facts(1, 1, true), facts(2, 1, true), facts(3, 1, true)];
    let b = [facts(3, 1, true), facts(1, 1, true), facts(2, 1, true)];
    assert_eq!(projection_digest(&a), projection_digest(&b));
}

#[test]
fn projection_digest_changes_with_any_placement_relevant_fact() {
    let base = [facts(1, 1, true), facts(2, 1, true)];
    let generation = [facts(1, 2, true), facts(2, 1, true)];
    let accepting = [facts(1, 1, false), facts(2, 1, true)];
    let mut hosting = base;
    hosting[1].resident_hosting = false;
    let mut gates = base;
    gates[0].task_gates = TaskAdmissionGates::CLOSED;
    let mut capabilities = base;
    capabilities[0].capabilities = ProcessCapabilities::TASK_EXECUTION;
    let digests = [
        projection_digest(&base),
        projection_digest(&generation),
        projection_digest(&accepting),
        projection_digest(&hosting),
        projection_digest(&gates),
        projection_digest(&capabilities),
    ];
    for (i, left) in digests.iter().enumerate() {
        for right in &digests[i + 1..] {
            assert_ne!(left, right);
        }
    }
}

#[test]
fn projection_digest_differs_from_view_digest_on_the_same_nodes() {
    let members = [facts(1, 1, true), facts(2, 1, true)];
    assert_ne!(
        projection_digest(&members),
        view_digest(&[(node(1), 1), (node(2), 1)])
    );
}

/// INV-07 穷举有界检验：4 节点全部 24 种排列、重复节点幂等性与增删节点最小扰动一致性。
#[test]
fn bounded_model_check_hrw_permutation_idempotence_and_consistency() {
    let nodes = [node(1), node(2), node(3), node(4)];
    let mut perms = Vec::new();
    let mut cur = nodes;
    fn permute(k: usize, arr: &mut [NodeId; 4], out: &mut Vec<[NodeId; 4]>) {
        if k == 1 {
            out.push(*arr);
            return;
        }
        permute(k - 1, arr, out);
        for i in 0..k - 1 {
            arr.swap(if k.is_multiple_of(2) { i } else { 0 }, k - 1);
            permute(k - 1, arr, out);
        }
    }
    permute(4, &mut cur, &mut perms);
    assert_eq!(perms.len(), 24);

    for k in 0..32u32 {
        let key = key_digest("resident", &format!("k-{k}"));
        let winner = hrw_winner(key, &nodes).unwrap();
        for p in &perms {
            assert_eq!(hrw_winner(key, p), Some(winner));
        }
        let with_dups = [nodes[0], nodes[1], nodes[2], nodes[3], winner, nodes[0]];
        assert_eq!(hrw_winner(key, &with_dups), Some(winner));

        let extra = node(99);
        let expanded = [nodes[0], nodes[1], nodes[2], nodes[3], extra];
        let w_expanded = hrw_winner(key, &expanded).unwrap();
        assert!(w_expanded == winner || w_expanded == extra);

        for &removed in &nodes {
            if removed != winner {
                let shrunk: Vec<NodeId> = nodes.into_iter().filter(|&n| n != removed).collect();
                assert_eq!(hrw_winner(key, &shrunk), Some(winner));
            }
        }
    }
}
