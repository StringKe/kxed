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
fn view_digest_is_deterministic() {
    let nodes = [(node(1), 1), (node(2), 1), (node(3), 1)];
    assert_eq!(view_digest(&nodes), view_digest(&nodes));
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
fn hrw_winner_is_deterministic() {
    let key = key_digest("resident", "room-1");
    let candidates = [node(10), node(20), node(30)];
    assert_eq!(hrw_winner(key, &candidates), hrw_winner(key, &candidates));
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

#[test]
fn pinned_resolve_finds_exact_incarnation() {
    let tag = pinned_tag(node(7), 3);
    let live = [(node(7), 3), (node(8), 1)];
    assert_eq!(pinned_resolve(tag, &live), Some(node(7)));
}

#[test]
fn pinned_resolve_is_unaffected_by_unrelated_membership_changes() {
    let tag = pinned_tag(node(7), 3);
    let small = [(node(7), 3)];
    let mut large: Vec<(NodeId, u64)> = (0..20).map(|i| (node(i), i as u64)).collect();
    large.push((node(7), 3));
    assert_eq!(pinned_resolve(tag, &small), Some(node(7)));
    assert_eq!(pinned_resolve(tag, &large), Some(node(7)));
}

#[test]
fn pinned_resolve_returns_none_when_incarnation_left() {
    let tag = pinned_tag(node(7), 3);
    let live = [(node(7), 4), (node(8), 1)];
    assert_eq!(pinned_resolve(tag, &live), None);
}

fn facts(id: u128, generation: u64, accepting: bool) -> MemberFacts {
    MemberFacts {
        node: node(id),
        generation,
        accepting,
        task_gates: TaskAdmissionGates::OPEN,
        capabilities: NodeCapabilities::ALL,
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
    capabilities[0].capabilities = NodeCapabilities::TASK_EXECUTION;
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
