use super::primitives::{cache_with, until};
use crate::cache::CacheError;
use crate::proptest_support::Rng;
use std::collections::BTreeMap;
use std::time::Duration;

#[tokio::test]
async fn a_sorted_set_ranks_by_score_then_member() {
    let cache = cache_with(&[]);
    let board = cache.sorted("week:42");
    board.add("b", 10).await.unwrap();
    board.add("a", 10).await.unwrap();
    board.add("c", 30).await.unwrap();
    assert_eq!(
        board.top(2).await.unwrap(),
        vec![("c".to_owned(), 30), ("a".to_owned(), 10)]
    );
    assert_eq!(board.rank("b").await.unwrap(), Some(2));
    assert_eq!(board.score("c").await.unwrap(), Some(30));
    assert_eq!(board.score("missing").await.unwrap(), None);
    assert!(board.remove("b").await.unwrap());
    assert!(!board.remove("b").await.unwrap());
    assert_eq!(board.top(10).await.unwrap().len(), 2);
}

#[tokio::test]
async fn increment_starts_from_zero() {
    let cache = cache_with(&[]);
    let board = cache.sorted("scores");
    assert_eq!(board.incr("a", 5).await.unwrap(), 5);
    assert_eq!(board.incr("a", -2).await.unwrap(), 3);
    assert_eq!(board.score("a").await.unwrap(), Some(3));
}

#[tokio::test]
async fn expire_removes_the_whole_set() {
    let cache = cache_with(&[]);
    let board = cache.sorted("brief");
    board.add("a", 1).await.unwrap();
    assert!(board.expire(Duration::from_millis(50)).await.unwrap());
    until("the sorted set to expire", async || {
        board.score("a").await.unwrap().is_none()
    })
    .await;
}

#[tokio::test]
async fn groups_and_names_are_separate_sets() {
    let cache = cache_with(&[]);
    cache.sorted_in("g1", "a").add("x", 1).await.unwrap();
    cache.sorted_in("g2", "a").add("x", 2).await.unwrap();
    assert_eq!(
        cache.sorted_in("g1", "a").score("x").await.unwrap(),
        Some(1)
    );
    assert_eq!(
        cache.sorted_in("g2", "a").score("x").await.unwrap(),
        Some(2)
    );
}

#[tokio::test]
async fn proptest_ranks_follow_a_stable_sort_after_each_operation() {
    const MEMBERS: [&str; 8] = ["b", "a", "aa", "A", "é", "e\u{301}", "九", "🍵"];
    let board = cache_with(&[]).sorted("scores");
    for seed in 0..32 {
        let mut rng = Rng::new(seed);
        let mut model = BTreeMap::<&str, i64>::new();
        board.clear().await.unwrap();
        for step in 0..96 {
            let member = *rng.choose(&MEMBERS);
            let value = *rng.choose(&[i64::MIN, -1, 0, 1, i64::MAX]);
            match rng.usize(24) {
                0 => {
                    board.clear().await.unwrap();
                    model.clear();
                }
                1 => {
                    assert_eq!(
                        board.expire(Duration::ZERO).await.unwrap(),
                        !model.is_empty()
                    );
                    model.clear();
                }
                2..=5 => assert_eq!(
                    board.remove(member).await.unwrap(),
                    model.remove(member).is_some()
                ),
                6..=12 => {
                    let old = model.get(member).copied().unwrap_or_default();
                    let result = board.incr(member, value).await;
                    match old.checked_add(value) {
                        Some(score) => {
                            assert_eq!(result, Ok(score));
                            model.insert(member, score);
                        }
                        None => assert_eq!(result, Err(CacheError::NotACounter)),
                    }
                }
                _ => {
                    board.add(member, value).await.unwrap();
                    model.insert(member, value);
                }
            }
            let mut expected: Vec<_> = model.iter().map(|(&k, &v)| (k.to_owned(), v)).collect();
            expected.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
            let n = rng.range(0, MEMBERS.len());
            assert_eq!(
                board.top(n).await.unwrap(),
                expected[..n.min(expected.len())]
            );
            for name in MEMBERS.into_iter().chain(MEMBERS.into_iter().rev()) {
                let rank = expected.iter().position(|(k, _)| k == name);
                assert_eq!(
                    board.rank(name).await.unwrap(),
                    rank,
                    "seed={seed} step={step} member={name}"
                );
            }
        }
    }
}

#[tokio::test]
async fn creating_a_board_charges_its_name_once_for_both_write_operations() {
    for name in ["x", "board", "茶🍵"] {
        for increment in [false, true] {
            let weight = (name.len() + "名".len() + 9) as u64;
            for capacity in [weight - 1, weight] {
                let cache = cache_with(&[("cache.max_capacity_bytes", &capacity.to_string())]);
                let board = cache.sorted(name);
                let write = if increment {
                    board.incr("名", 1).await.map(drop)
                } else {
                    board.add("名", 1).await
                };
                if capacity == weight {
                    write.unwrap();
                    assert_eq!(board.incr("名", 2).await.unwrap(), 3);
                    assert_eq!(cache.memory_usage().await.unwrap().weighted_bytes, weight);
                } else {
                    assert_eq!(write, Err(CacheError::ValueTooLarge));
                    assert_eq!(cache.memory_usage().await.unwrap().entries, 0);
                }
            }
        }
    }
}

#[tokio::test]
async fn clearing_the_board_releases_only_its_own_weight() {
    for capacity in [16, 64, 256] {
        let cache = cache_with(&[("cache.max_capacity_bytes", &capacity.to_string())]);
        cache.insert("k", vec![0_u8; capacity - 1]).await.unwrap();
        let before = cache.memory_usage().await.unwrap();
        assert_eq!(before.weighted_bytes, capacity as u64);
        let board = cache.sorted("s");
        board.add("a", 1).await.unwrap();
        assert_eq!(
            cache.memory_usage().await.unwrap().weighted_bytes,
            before.weighted_bytes + 11
        );
        board.clear().await.unwrap();
        assert_eq!(cache.memory_usage().await.unwrap(), before);
        assert!(cache.get("k").await.unwrap().is_some());
    }
}

#[tokio::test]
async fn rank_reads_preserve_capacity_and_failed_writes_preserve_ranks() {
    let cache = cache_with(&[("cache.max_capacity_bytes", "21")]);
    let board = cache.sorted("s");
    board.add("b", 1).await.unwrap();
    board.add("a", 1).await.unwrap();
    let usage = cache.memory_usage().await.unwrap();
    assert_eq!(usage.weighted_bytes, 21);
    for _ in 0..2 {
        assert_eq!(board.rank("b").await.unwrap(), Some(1));
        assert_eq!(board.rank("a").await.unwrap(), Some(0));
        assert_eq!(board.add("c", 3).await, Err(CacheError::ValueTooLarge));
        assert_eq!(board.rank("c").await.unwrap(), None);
        assert_eq!(cache.memory_usage().await.unwrap(), usage);
    }
    board.incr("b", 1).await.unwrap();
    assert_eq!(board.rank("b").await.unwrap(), Some(0));
    assert_eq!(board.rank("a").await.unwrap(), Some(1));
}

#[tokio::test]
async fn multi_level_order_tree_splits_merges_and_drains_cleanly() {
    let cache = cache_with(&[("cache.max_capacity_bytes", "4194304")]);
    let board = cache.sorted("large");
    let n = 1_500usize;
    let mut model = BTreeMap::<String, i64>::new();
    for i in 0..n {
        let member = format!("p:{i:04}");
        let score = ((i * 7919) % 500) as i64 - 250;
        board.add(&member, score).await.unwrap();
        model.insert(member, score);
    }
    for i in (0..n).step_by(3) {
        let member = format!("p:{i:04}");
        let next = board.incr(&member, 137).await.unwrap();
        model.insert(member, next);
    }
    for i in (0..n).step_by(2) {
        let member = format!("p:{i:04}");
        assert!(board.remove(&member).await.unwrap());
        model.remove(&member);
    }
    let mut expected: Vec<_> = model.iter().map(|(k, &v)| (k.clone(), v)).collect();
    expected.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    assert_eq!(board.top(25).await.unwrap(), expected[..25]);
    for (rank, (member, score)) in expected.iter().enumerate() {
        assert_eq!(board.score(member).await.unwrap(), Some(*score));
        assert_eq!(board.rank(member).await.unwrap(), Some(rank));
    }
    for (member, _) in &expected {
        assert!(board.remove(member).await.unwrap());
    }
    assert!(board.top(10).await.unwrap().is_empty());
    assert_eq!(board.rank("p:0001").await.unwrap(), None);
}

#[tokio::test]
async fn len_range_add_many_replace_all_and_around_work_on_local_backend() {
    let cache = cache_with(&[]);
    let board = cache.sorted("lb");

    assert_eq!(board.len().await.unwrap(), 0);
    assert!(board.range(0, 10).await.unwrap().is_empty());
    assert_eq!(board.around("missing", 2).await.unwrap(), None);

    // add_many 空切片不创建集合
    board.add_many(&[]).await.unwrap();
    assert_eq!(board.len().await.unwrap(), 0);

    // add_many 含重复成员（后者覆盖前者）与同分成员
    board
        .add_many(&[
            ("d".to_owned(), 10),
            ("b".to_owned(), 20),
            ("a".to_owned(), 20),
            ("c".to_owned(), 30),
            ("d".to_owned(), 25),
            ("e".to_owned(), 5),
        ])
        .await
        .unwrap();
    // 期望顺序: c(30), d(25), a(20), b(20), e(5)
    assert_eq!(board.len().await.unwrap(), 5);
    assert!(board.range(0, 0).await.unwrap().is_empty());
    assert!(board.range(5, 3).await.unwrap().is_empty());
    assert_eq!(
        board.range(0, 2).await.unwrap(),
        vec![("c".to_owned(), 30), ("d".to_owned(), 25)]
    );
    assert_eq!(
        board.range(2, 2).await.unwrap(),
        vec![("a".to_owned(), 20), ("b".to_owned(), 20)]
    );
    assert_eq!(
        board.range(3, 10).await.unwrap(),
        vec![("b".to_owned(), 20), ("e".to_owned(), 5)]
    );

    // around 边界：首名、中间、末名、radius=0、超大 radius、不存在
    assert_eq!(board.around("missing", 1).await.unwrap(), None);
    assert_eq!(
        board.around("c", 1).await.unwrap(),
        Some(vec![(1, "c".to_owned(), 30), (2, "d".to_owned(), 25)])
    );
    assert_eq!(
        board.around("a", 0).await.unwrap(),
        Some(vec![(3, "a".to_owned(), 20)])
    );
    assert_eq!(
        board.around("a", 1).await.unwrap(),
        Some(vec![
            (2, "d".to_owned(), 25),
            (3, "a".to_owned(), 20),
            (4, "b".to_owned(), 20),
        ])
    );
    assert_eq!(
        board.around("e", 2).await.unwrap(),
        Some(vec![
            (3, "a".to_owned(), 20),
            (4, "b".to_owned(), 20),
            (5, "e".to_owned(), 5),
        ])
    );
    assert_eq!(
        board.around("a", usize::MAX).await.unwrap(),
        Some(vec![
            (1, "c".to_owned(), 30),
            (2, "d".to_owned(), 25),
            (3, "a".to_owned(), 20),
            (4, "b".to_owned(), 20),
            (5, "e".to_owned(), 5),
        ])
    );

    // replace_all 带 TTL：原子替换并在到期后整表失效
    board
        .replace_all(
            &[
                ("x".to_owned(), 100),
                ("y".to_owned(), 50),
                ("x".to_owned(), 80),
            ],
            Some(Duration::from_millis(80)),
        )
        .await
        .unwrap();
    assert_eq!(board.len().await.unwrap(), 2);
    assert_eq!(
        board.range(0, 10).await.unwrap(),
        vec![("x".to_owned(), 80), ("y".to_owned(), 50)]
    );
    assert_eq!(board.score("c").await.unwrap(), None);

    until("replace_all ttl to expire", async || {
        board.len().await.unwrap() == 0
    })
    .await;
    assert_eq!(board.around("x", 1).await.unwrap(), None);

    // replace_all 不带 TTL：清除原有 TTL；空切片清空集合
    board
        .replace_all(&[("k".to_owned(), 1)], Some(Duration::from_millis(60)))
        .await
        .unwrap();
    board
        .replace_all(&[("k".to_owned(), 2)], None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(board.len().await.unwrap(), 1);
    assert_eq!(board.score("k").await.unwrap(), Some(2));

    board.replace_all(&[], None).await.unwrap();
    assert_eq!(board.len().await.unwrap(), 0);
}

#[tokio::test]
async fn add_many_and_replace_all_preserve_state_on_capacity_overflow() {
    // key "s"(1) + "a"(1+9) + "b"(1+9) = 21 bytes
    let cache = cache_with(&[("cache.max_capacity_bytes", "21")]);
    let board = cache.sorted("s");
    board
        .add_many(&[("a".to_owned(), 10), ("b".to_owned(), 20)])
        .await
        .unwrap();
    let usage = cache.memory_usage().await.unwrap();
    assert_eq!(usage.weighted_bytes, 21);

    // 超容量 add_many 必须整体失败，不能部分写入
    assert_eq!(
        board
            .add_many(&[("a".to_owned(), 99), ("c".to_owned(), 30)])
            .await,
        Err(CacheError::ValueTooLarge)
    );
    assert_eq!(board.len().await.unwrap(), 2);
    assert_eq!(board.score("a").await.unwrap(), Some(10));
    assert_eq!(board.score("c").await.unwrap(), None);
    assert_eq!(cache.memory_usage().await.unwrap(), usage);

    // 超容量 replace_all 必须保留旧集合不被破坏
    assert_eq!(
        board
            .replace_all(
                &[
                    ("x".to_owned(), 1),
                    ("y".to_owned(), 2),
                    ("z".to_owned(), 3),
                ],
                None
            )
            .await,
        Err(CacheError::ValueTooLarge)
    );
    assert_eq!(board.len().await.unwrap(), 2);
    assert_eq!(board.score("b").await.unwrap(), Some(20));
    assert_eq!(cache.memory_usage().await.unwrap(), usage);

    // 刚好满足容量的 replace_all 正常替换
    board
        .replace_all(&[("x".to_owned(), 5), ("y".to_owned(), 6)], None)
        .await
        .unwrap();
    assert_eq!(
        board.range(0, 10).await.unwrap(),
        vec![("y".to_owned(), 6), ("x".to_owned(), 5)]
    );
    assert_eq!(cache.memory_usage().await.unwrap(), usage);
}

#[tokio::test]
async fn range_and_around_match_model_on_multi_level_order_tree() {
    let cache = cache_with(&[("cache.max_capacity_bytes", "4194304")]);
    let board = cache.sorted("paged");
    let entries: Vec<(String, i64)> = (0..260)
        .map(|i| (format!("u:{i:03}"), ((i * 37) % 40) as i64))
        .collect();
    board.add_many(&entries).await.unwrap();
    assert_eq!(board.len().await.unwrap(), 260);

    let mut expected = entries;
    expected.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    for offset in [0usize, 1, 31, 32, 33, 128, 250, 259, 260] {
        for limit in [0usize, 1, 15, 64] {
            let end = offset.saturating_add(limit).min(expected.len());
            let want = if offset >= expected.len() {
                Vec::new()
            } else {
                expected[offset..end].to_vec()
            };
            assert_eq!(
                board.range(offset, limit).await.unwrap(),
                want,
                "offset={offset} limit={limit}"
            );
        }
    }

    for idx in [0usize, 1, 31, 32, 127, 258, 259] {
        let member = &expected[idx].0;
        let radius = 3usize;
        let start = idx.saturating_sub(radius);
        let end = (idx + radius + 1).min(expected.len());
        let want: Vec<(u64, String, i64)> = expected[start..end]
            .iter()
            .enumerate()
            .map(|(i, (m, s))| ((start + i + 1) as u64, m.clone(), *s))
            .collect();
        assert_eq!(
            board.around(member, radius).await.unwrap(),
            Some(want),
            "idx={idx} member={member}"
        );
    }
}
