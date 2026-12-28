#![cfg(feature = "draw")]
//! 等概率与不放回：样本量固定，卡方阈值取自由度对应的 1e-7 尾概率以上，正确实现不会偶然失败。
//! 「与任意位置交换」这类偏置写法在同样样本量下的统计量高出阈值一个数量级。

use kxed_utils::draw::{Commitment, DrawError, Seed, pick_without_replacement, shuffle};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

fn chi_square<K: Hash + Eq>(counts: &HashMap<K, u64>, outcomes: usize, rounds: u64) -> f64 {
    assert_eq!(counts.len(), outcomes, "every outcome appears");
    let expected = rounds as f64 / outcomes as f64;
    counts
        .values()
        .map(|&seen| (seen as f64 - expected).powi(2) / expected)
        .sum()
}

#[test]
fn every_permutation_of_a_shuffle_is_equally_likely() {
    const ROUNDS: u64 = 60_000;
    let mut counts = HashMap::new();
    for _ in 0..ROUNDS {
        let mut items = [0u8, 1, 2];
        shuffle(&mut items).unwrap();
        *counts.entry(items).or_insert(0) += 1;
    }
    let statistic = chi_square(&counts, 6, ROUNDS);
    assert!(statistic < 40.0, "chi-square {statistic} over {counts:?}");
}

#[test]
fn every_ordered_pick_is_equally_likely() {
    const ROUNDS: u64 = 100_000;
    let pool = ['a', 'b', 'c', 'd', 'e'];
    let mut counts = HashMap::new();
    for _ in 0..ROUNDS {
        let picked = pick_without_replacement(&pool, 2).unwrap();
        *counts.entry(picked).or_insert(0) += 1;
    }
    let statistic = chi_square(&counts, 20, ROUNDS);
    assert!(statistic < 75.0, "chi-square {statistic} over {counts:?}");
}

/// 见证流由种子确定，换一批种子同样等概率；结果是确定的，这条用例要么一直通过要么一直失败。
#[test]
fn seeded_shuffles_are_equally_likely_across_seeds() {
    const ROUNDS: u64 = 60_000;
    let mut counts = HashMap::new();
    for round in 0..ROUNDS {
        let mut bytes = [0u8; 32];
        bytes[..8].copy_from_slice(&round.to_le_bytes());
        let (_, reveal) = Commitment::new(Seed::from_bytes(bytes));
        let mut items = [0u8, 1, 2];
        reveal.shuffle(&mut items);
        *counts.entry(items).or_insert(0) += 1;
    }
    let statistic = chi_square(&counts, 6, ROUNDS);
    assert!(statistic < 40.0, "chi-square {statistic} over {counts:?}");
}

#[test]
fn a_pick_never_repeats_an_item_and_stays_inside_the_pool() {
    let deck: Vec<u16> = (0..52).collect();
    for _ in 0..1_000 {
        let hand = pick_without_replacement(&deck, 30).unwrap();
        let distinct: HashSet<_> = hand.iter().collect();
        assert_eq!(distinct.len(), 30, "{hand:?}");
        assert!(hand.iter().all(|card| deck.contains(card)), "{hand:?}");
    }
    let mut everything = pick_without_replacement(&deck, 52).unwrap();
    everything.sort_unstable();
    assert_eq!(everything, deck);
    assert!(pick_without_replacement(&deck, 0).unwrap().is_empty());
    assert_eq!(
        pick_without_replacement(&deck, 53).unwrap_err(),
        DrawError::PoolTooSmall {
            pool: 52,
            wanted: 53
        }
    );
}

#[test]
fn a_shuffle_keeps_every_item_exactly_once() {
    let mut deck: Vec<u16> = (0..52).collect();
    shuffle(&mut deck).unwrap();
    let mut sorted = deck.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..52).collect::<Vec<_>>());
    let mut empty: [u8; 0] = [];
    shuffle(&mut empty).unwrap();
}
