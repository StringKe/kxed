//! 属性测试：覆盖 `ReplayWindow` 零容量保护、未预检陈旧 commit 防护与位图精确参考模型一致性（对应 fix 6ce58768f）。

use super::replay::{ReplayWindow, SenderId, WINDOW};
use crate::fabric::auth::KEY_ID_LEN;
use proptest::prelude::*;
use ring::aead::{LessSafeKey, UnboundKey, AES_256_GCM};
use std::collections::HashSet;
use std::time::Duration;

fn test_key() -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &[0x42; 32]).unwrap())
}

fn sender(id: u64) -> SenderId {
    let mut salt = [0u8; 16];
    salt[..8].copy_from_slice(&id.to_le_bytes());
    ([0; KEY_ID_LEN], salt)
}

proptest! {
    #[test]
    fn proptest_replay_window_zero_capacity_never_panics_or_grows(
        ops in prop::collection::vec((0u64..8, any::<u64>(), any::<bool>()), 1..64),
    ) {
        let mut window = ReplayWindow::with_capacity(Duration::from_secs(60), 0);
        for (id, counter, with_key) in ops {
            let sid = sender(id);
            prop_assert!(!window.is_replayed(&sid, counter));
            window.commit(sid, counter, with_key.then(test_key));
            prop_assert_eq!(window.len(), 0);
        }
    }

    #[test]
    fn proptest_replay_window_matches_reference_oracle_including_stale_commits(
        first in 0u64..4096,
        steps in prop::collection::vec(
            (prop_oneof![
                0u64..2048,
                (WINDOW.saturating_sub(4))..=(WINDOW + 8),
                any::<u64>().prop_map(|v| v % 10_000),
            ], any::<bool>()),
            1..80
        ),
    ) {
        let sid = sender(1);
        let mut window = ReplayWindow::new(Duration::from_secs(60));
        let mut seen = HashSet::new();
        let mut top = first;

        window.commit(sid, first, Some(test_key()));
        seen.insert(first);

        for (counter, check_first) in steps {
            let expected_before =
                seen.contains(&counter) || (top >= counter && top - counter >= WINDOW);
            prop_assert_eq!(window.is_replayed(&sid, counter), expected_before);

            if !check_first || !expected_before {
                window.commit(sid, counter, None);
                if counter > top {
                    top = counter;
                }
                if top - counter < WINDOW {
                    seen.insert(counter);
                }
            }

            for probe in top.saturating_sub(WINDOW + 4)..=top.saturating_add(3) {
                let expected = seen.contains(&probe) || (top >= probe && top - probe >= WINDOW);
                prop_assert_eq!(
                    window.is_replayed(&sid, probe),
                    expected,
                    "top={} probe={}",
                    top,
                    probe
                );
            }
        }
    }

    #[test]
    fn proptest_replay_window_capacity_bound_never_exceeded(
        capacity in 1usize..16,
        commits in prop::collection::vec((0u64..32, 0u64..2000), 1..100),
    ) {
        let mut window = ReplayWindow::with_capacity(Duration::from_secs(60), capacity);
        for (id, counter) in commits {
            let sid = sender(id);
            let key = window.key(&sid).is_none().then(test_key);
            window.commit(sid, counter, key);
            prop_assert!(window.len() <= capacity);
        }
    }
}
