use super::chain::followers_digest;
use super::fingerprint::Fingerprint;
use crate::task::durable::envelope::Envelope;
use crate::task::durable::followers::{Follower, Followers};
use crate::task::storage::{StoredTaskType, TaskAdmission};
use crate::task::{
    CancellationToken, InstanceTrigger, RetryPolicy, TaskId, TaskMode, TaskOptions, TaskOrigin,
    TaskPriority,
};
use bytes::Bytes;
use kxed_core::TraceContext;
use kxed_core::audit::Actor;
use proptest::collection::vec;
use proptest::prelude::*;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChainNode {
    mode: TaskMode,
    kind: u64,
    name: String,
    version: u32,
    payload: Vec<u8>,
    then: Vec<ChainNode>,
    catch: Vec<ChainNode>,
}

#[derive(Clone, Debug)]
struct NoiseProfile {
    request_id: Option<String>,
    trace: Option<TraceContext>,
    ciphertext_nonce: Vec<u8>,
    task_id: [u8; 16],
    due_unix_ms: i64,
    priority: TaskPriority,
    actor_id: String,
}

fn arb_mode() -> impl Strategy<Value = TaskMode> {
    prop_oneof![
        Just(TaskMode::Normal),
        Just(TaskMode::Map),
        Just(TaskMode::MapReduce),
    ]
}

fn arb_priority() -> impl Strategy<Value = TaskPriority> {
    prop_oneof![
        Just(TaskPriority::Low),
        Just(TaskPriority::Normal),
        Just(TaskPriority::High),
    ]
}

fn arb_noise() -> impl Strategy<Value = NoiseProfile> {
    (
        proptest::option::of("[a-z0-9-]{4,24}"),
        proptest::option::of((any::<[u8; 16]>(), any::<[u8; 8]>(), any::<u8>()).prop_map(
            |(trace_id, span_id, flags)| TraceContext {
                trace_id,
                span_id,
                flags,
            },
        )),
        vec(any::<u8>(), 0..32),
        any::<[u8; 16]>(),
        any::<i64>(),
        arb_priority(),
        "[a-z0-9]{3,16}",
    )
        .prop_map(
            |(request_id, trace, ciphertext_nonce, task_id, due_unix_ms, priority, actor_id)| {
                NoiseProfile {
                    request_id,
                    trace,
                    ciphertext_nonce,
                    task_id,
                    due_unix_ms,
                    priority,
                    actor_id,
                }
            },
        )
}

fn arb_leaf_node() -> impl Strategy<Value = ChainNode> {
    (
        arb_mode(),
        any::<u64>(),
        "[a-z][a-z0-9._]{2,16}",
        any::<u32>(),
        vec(any::<u8>(), 0..64),
    )
        .prop_map(|(mode, kind, name, version, payload)| ChainNode {
            mode,
            kind,
            name,
            version,
            payload,
            then: Vec::new(),
            catch: Vec::new(),
        })
}

fn arb_chain_node(depth: u8) -> BoxedStrategy<ChainNode> {
    if depth == 0 {
        return arb_leaf_node().boxed();
    }
    (
        arb_leaf_node(),
        vec(arb_chain_node(depth - 1), 0..=2),
        vec(arb_chain_node(depth - 1), 0..=2),
    )
        .prop_map(|(mut node, then, catch)| {
            node.then = then;
            node.catch = catch;
            node
        })
        .boxed()
}

fn arb_non_empty_chain() -> impl Strategy<Value = ChainNode> {
    (
        arb_leaf_node(),
        vec(arb_chain_node(1), 0..=3),
        vec(arb_chain_node(1), 0..=3),
        arb_chain_node(1),
        any::<bool>(),
    )
        .prop_map(|(mut root, mut then, mut catch, extra, in_then)| {
            if then.is_empty() && catch.is_empty() {
                if in_then {
                    then.push(extra);
                } else {
                    catch.push(extra);
                }
            }
            root.then = then;
            root.catch = catch;
            root
        })
}

fn build_followers(node: &ChainNode, noise: &NoiseProfile, salt: u64) -> Followers {
    let then = node
        .then
        .iter()
        .enumerate()
        .map(|(idx, child)| {
            build_follower(child, noise, salt.wrapping_mul(31).wrapping_add(idx as u64))
        })
        .collect();
    let catch = node
        .catch
        .iter()
        .enumerate()
        .map(|(idx, child)| {
            build_follower(
                child,
                noise,
                salt.wrapping_mul(37).wrapping_add(idx as u64 + 1),
            )
        })
        .collect();
    Followers { then, catch }
}

fn build_follower(node: &ChainNode, noise: &NoiseProfile, salt: u64) -> Follower {
    let followers = build_followers(node, noise, salt.wrapping_add(1));
    let options = TaskOptions::default().with_followers(followers);
    let payload = Bytes::from(node.payload.clone());
    let origin = TaskOrigin::Instance(InstanceTrigger::Now);
    let fp = Fingerprint::from_parts(
        node.kind,
        node.version,
        node.mode,
        &payload,
        origin.clone(),
        &options,
    );
    let fingerprint = fp.admission_digest().expect("follower digest");

    let mut envelope = Envelope::new(node.mode, payload, origin, None, &options);
    envelope.request_id = noise.request_id.clone();
    let mut input = envelope.encode().expect("envelope encode").to_vec();
    input.extend_from_slice(&noise.ciphertext_nonce);
    input.extend_from_slice(&salt.to_le_bytes());

    let mut task_id = noise.task_id;
    task_id[0] ^= (salt & 0xff) as u8;
    let actor = Actor::new("user", noise.actor_id.clone()).expect("valid actor");

    let admission = TaskAdmission {
        id: TaskId::from_bytes(task_id),
        task_type: StoredTaskType {
            kind: node.kind,
            name: node.name.clone(),
            version: node.version,
        },
        input: Bytes::from(input),
        due_unix_ms: noise.due_unix_ms.wrapping_add(salt as i64),
        scheduled: false,
        idempotency: None,
        fingerprint,
        actor,
        priority: noise.priority,
        trace: noise.trace,
        exclusive: None,
        unique: None,
    };
    Follower::new(node.mode, admission)
}

fn build_root_fingerprint(root: &ChainNode, noise: &NoiseProfile) -> (Fingerprint, Followers) {
    let followers = build_followers(root, noise, 7);
    let options = TaskOptions::default().with_followers(followers.clone());
    let payload = Bytes::from(root.payload.clone());
    let fp = Fingerprint::from_parts(
        root.kind,
        root.version,
        root.mode,
        &payload,
        TaskOrigin::Instance(InstanceTrigger::Now),
        &options,
    );
    (fp, followers)
}

/// 旧版本摘要的对照组：直接对基础指纹字段做 v1 摘要，完全忽略 `followers` 后继链。
fn legacy_admission_digest(fp: &Fingerprint) -> [u8; 32] {
    let bytes = postcard::to_stdvec(fp).expect("fingerprint serializes");
    blake3::derive_key("kxed.task.storage.admission.v1", &bytes)
}

fn collect_follower_paths(
    node: &ChainNode,
    prefix: &mut Vec<(bool, usize)>,
    out: &mut Vec<Vec<(bool, usize)>>,
) {
    for (idx, child) in node.then.iter().enumerate() {
        prefix.push((true, idx));
        out.push(prefix.clone());
        collect_follower_paths(child, prefix, out);
        prefix.pop();
    }
    for (idx, child) in node.catch.iter().enumerate() {
        prefix.push((false, idx));
        out.push(prefix.clone());
        collect_follower_paths(child, prefix, out);
        prefix.pop();
    }
}

fn mutate_payload_at(node: &mut ChainNode, path: &[(bool, usize)], xor_byte: u8) {
    let Some((&(is_then, idx), rest)) = path.split_first() else {
        let delta = if xor_byte == 0 { 1 } else { xor_byte };
        if let Some(first) = node.payload.first_mut() {
            *first ^= delta;
        } else {
            node.payload.push(delta);
        }
        return;
    };
    let branch = if is_then {
        &mut node.then
    } else {
        &mut node.catch
    };
    mutate_payload_at(&mut branch[idx], rest, xor_byte);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn proptest_same_chain_with_different_noise_has_identical_digest(
        chain in arb_chain_node(2),
        noise_a in arb_noise(),
        noise_b in arb_noise(),
    ) {
        let (fp_a, followers_a) = build_root_fingerprint(&chain, &noise_a);
        let (fp_b, followers_b) = build_root_fingerprint(&chain, &noise_b);

        prop_assert_eq!(followers_digest(&followers_a), followers_digest(&followers_b));
        prop_assert_eq!(&fp_a, &fp_b);
        prop_assert_eq!(
            fp_a.admission_digest().expect("digest a"),
            fp_b.admission_digest().expect("digest b"),
        );
    }

    #[test]
    fn proptest_plain_task_without_chain_matches_single_task_digest_byte_for_byte(
        root in arb_leaf_node(),
        timeout_ms in proptest::option::of(1u64..=60_000),
        max_attempts in 1u32..=8,
        linked in any::<bool>(),
    ) {
        let mut options = TaskOptions::default().with_retry(RetryPolicy::fixed(
            max_attempts,
            Duration::from_millis(50),
        ));
        if let Some(ms) = timeout_ms {
            options = options.with_timeout(Duration::from_millis(ms));
        }
        if linked {
            options = options.with_cancellation(CancellationToken::new());
        }
        let payload = Bytes::from(root.payload);
        let fp = Fingerprint::from_parts(
            root.kind,
            root.version,
            root.mode,
            &payload,
            TaskOrigin::Instance(InstanceTrigger::Now),
            &options,
        );

        prop_assert!(followers_digest(options.followers()).is_none());
        prop_assert_eq!(
            fp.admission_digest().expect("plain digest"),
            legacy_admission_digest(&fp),
        );
    }

    #[test]
    fn proptest_mutating_any_follower_payload_changes_digest(
        chain in arb_non_empty_chain(),
        noise in arb_noise(),
        pick in any::<usize>(),
        xor_byte in any::<u8>(),
    ) {
        let mut paths = Vec::new();
        collect_follower_paths(&chain, &mut Vec::new(), &mut paths);
        prop_assert!(!paths.is_empty());

        let target_path = &paths[pick % paths.len()];
        let mut mutated = chain.clone();
        mutate_payload_at(&mut mutated, target_path, xor_byte);

        let (fp_before, _) = build_root_fingerprint(&chain, &noise);
        let (fp_after, _) = build_root_fingerprint(&mutated, &noise);

        prop_assert_ne!(
            fp_before.admission_digest().expect("before"),
            fp_after.admission_digest().expect("after"),
        );
        prop_assert_eq!(
            legacy_admission_digest(&fp_before),
            legacy_admission_digest(&fp_after),
        );
    }

    #[test]
    fn proptest_swapping_follower_order_changes_digest(
        mut root in arb_leaf_node(),
        a in arb_chain_node(1),
        b in arb_chain_node(1),
        in_then in any::<bool>(),
        noise in arb_noise(),
    ) {
        prop_assume!(a != b);
        let mut swapped = root.clone();
        if in_then {
            root.then = vec![a.clone(), b.clone()];
            swapped.then = vec![b, a];
        } else {
            root.catch = vec![a.clone(), b.clone()];
            swapped.catch = vec![b, a];
        }

        let (fp_orig, _) = build_root_fingerprint(&root, &noise);
        let (fp_swap, _) = build_root_fingerprint(&swapped, &noise);

        prop_assert_ne!(
            fp_orig.admission_digest().expect("orig"),
            fp_swap.admission_digest().expect("swap"),
        );
        prop_assert_eq!(
            legacy_admission_digest(&fp_orig),
            legacy_admission_digest(&fp_swap),
        );
    }

    #[test]
    fn proptest_moving_follower_between_then_and_catch_changes_digest(
        chain in arb_non_empty_chain(),
        noise in arb_noise(),
    ) {
        let mut moved = chain.clone();
        if let Some(item) = moved.then.pop() {
            moved.catch.push(item);
        } else if let Some(item) = moved.catch.pop() {
            moved.then.push(item);
        }
        prop_assume!(moved.then != chain.then || moved.catch != chain.catch);

        let (fp_orig, _) = build_root_fingerprint(&chain, &noise);
        let (fp_moved, _) = build_root_fingerprint(&moved, &noise);

        prop_assert_ne!(
            fp_orig.admission_digest().expect("orig"),
            fp_moved.admission_digest().expect("moved"),
        );
        prop_assert_eq!(
            legacy_admission_digest(&fp_orig),
            legacy_admission_digest(&fp_moved),
        );
    }

    #[test]
    fn proptest_legacy_ignores_chain_while_current_distinguishes_plain_from_chained(
        chained in arb_non_empty_chain(),
        noise in arb_noise(),
    ) {
        let mut plain = chained.clone();
        plain.then.clear();
        plain.catch.clear();

        let (fp_plain, followers_plain) = build_root_fingerprint(&plain, &noise);
        let (fp_chained, followers_chained) = build_root_fingerprint(&chained, &noise);

        prop_assert!(followers_digest(&followers_plain).is_none());
        prop_assert!(followers_digest(&followers_chained).is_some());

        prop_assert_ne!(
            fp_plain.admission_digest().expect("plain"),
            fp_chained.admission_digest().expect("chained"),
        );
        prop_assert_eq!(
            legacy_admission_digest(&fp_plain),
            legacy_admission_digest(&fp_chained),
        );
    }
}
