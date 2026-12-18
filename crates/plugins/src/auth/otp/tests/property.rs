//! 状态机属性测试：覆盖 OTP 原子事务防双花、错误尝试上限与 CAS 并发隔离（对应 fix 8e162408d, 9744a247e）。

use super::support::{boot_with_cache, otp_service};
use crate::auth::otp::{OtpError, OtpIssueOptions};
use crate::proptest_support::run_cases;
use std::time::Duration;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn otp_state_machine_never_double_spends_and_enforces_attempt_limit() {
    let mut running = boot_with_cache().await;
    let otp = otp_service(&running);

    let mut scenarios = Vec::new();
    run_cases(40, 0x079_ca51, |rng, seed| {
        let purpose = format!("p_{}", rng.ident(1, 5));
        let subject = format!("u_{}_{seed:x}", rng.ident(1, 5));
        let max_attempts = rng.range(1, 4) as u32;
        let ops: Vec<bool> = (0..rng.range(2, 8)).map(|_| rng.bool()).collect();
        scenarios.push((seed, purpose, subject, max_attempts, ops));
    });

    for (seed, purpose, subject, max_attempts, ops) in scenarios {
        let issued = otp
            .issue(
                &purpose,
                &subject,
                OtpIssueOptions::new()
                    .with_ttl(Duration::from_secs(60))
                    .with_cooldown(Duration::ZERO)
                    .with_max_attempts(max_attempts),
            )
            .await
            .unwrap();

        let wrong_code = if issued.code.starts_with('0') {
            format!("9{}", &issued.code[1..])
        } else {
            format!("0{}", &issued.code[1..])
        };

        let mut consumed = false;
        let mut wrong_attempts = 0u32;

        for (step, try_correct) in ops.into_iter().enumerate() {
            let code = if try_correct {
                &issued.code
            } else {
                &wrong_code
            };
            let res = otp.verify(&purpose, &subject, code).await;

            if consumed {
                assert!(
                    matches!(res, Err(OtpError::NotFound | OtpError::Locked)),
                    "seed={seed} step={step} already consumed OTP must never verify again: {res:?}"
                );
            } else if try_correct {
                let verified = res.unwrap_or_else(|err| {
                    panic!(
                        "seed={seed} step={step} valid OTP before exhaustion must succeed: {err:?}"
                    )
                });
                assert_eq!(verified.purpose, purpose, "seed={seed}");
                assert_eq!(verified.target, subject, "seed={seed}");
                consumed = true;
            } else {
                wrong_attempts += 1;
                if wrong_attempts >= max_attempts {
                    assert!(
                        matches!(res, Err(OtpError::Locked)),
                        "seed={seed} step={step} expected Locked at {wrong_attempts}/{max_attempts}, got {res:?}"
                    );
                    consumed = true;
                } else {
                    assert!(
                        matches!(res, Err(OtpError::InvalidCode { .. })),
                        "seed={seed} step={step} expected InvalidCode at {wrong_attempts}/{max_attempts}, got {res:?}"
                    );
                }
            }
        }
    }

    running.shutdown().await.unwrap();
}

#[test]
fn proptest_otp_locked_and_expired_preserve_cooldown_state_machine() {
    use crate::auth::otp::decision::{
        decide_issue, decide_verify, to_unix_ms, ResolvedIssueOptions,
    };
    use crate::auth::otp::{OtpFormat, OtpRecord, OtpStoreMutation};

    run_cases(128, 0x6ce5_8768_0001, |rng, seed| {
        let purpose = format!("p_{}", rng.ident(1, 5));
        let target = format!("u_{}_{seed:x}", rng.ident(1, 5));
        let max_attempts = rng.range(1, 5) as u32;
        let ttl_ms = rng.range(100, 60_000) as u64;
        let cooldown_ms = rng.range(10_000, 120_000) as u64;

        let mut issued_slot = None;
        let issue_decision = decide_issue(
            None,
            &purpose,
            &target,
            ResolvedIssueOptions {
                ttl: Duration::from_millis(ttl_ms),
                cooldown: Duration::from_millis(cooldown_ms),
                max_attempts,
                format: OtpFormat::Numeric { len: 6 },
                case_insensitive: false,
                metadata: None,
            },
            &mut issued_slot,
        );
        let issued = issued_slot.expect("initial issue must produce code");
        let mut stored: Option<OtpRecord> = match issue_decision.mutation {
            OtpStoreMutation::Save { record, ttl } => {
                assert!(
                    ttl >= Duration::from_millis(ttl_ms.max(cooldown_ms)),
                    "seed={seed}: storage ttl must cover max(ttl, cooldown)"
                );
                Some(record)
            }
            other => panic!("seed={seed}: expected Save, got {other:?}"),
        };

        let wrong_code = if issued.code.starts_with('0') {
            format!("9{}", &issued.code[1..])
        } else {
            format!("0{}", &issued.code[1..])
        };

        // 刷错直至触发 Locked。
        for attempt in 1..=max_attempts {
            let dec = decide_verify(stored.clone(), &purpose, &target, &wrong_code);
            match dec.mutation {
                OtpStoreMutation::Save { record, .. } => stored = Some(record),
                OtpStoreMutation::Delete => stored = None,
                OtpStoreMutation::Keep => {}
            }
            if attempt < max_attempts {
                assert!(
                    matches!(dec.outcome, Err(OtpError::InvalidCode { .. })),
                    "seed={seed}: attempt {attempt}/{max_attempts} expected InvalidCode"
                );
            } else {
                assert!(
                    matches!(dec.outcome, Err(OtpError::Locked)),
                    "seed={seed}: attempt {attempt}/{max_attempts} expected Locked"
                );
            }
        }

        // 锁定后原码哈希已清空且仍在冷却期内：重发必须返回 Cooldown，且拿原码再验证也绝不可成功。
        let now_ms = to_unix_ms(kxed_core::clock::now());
        if let Some(rec) = stored.as_ref() {
            assert!(
                rec.code_hash.is_empty() && rec.salt.is_empty(),
                "seed={seed}: locked record must wipe code_hash and salt"
            );
            if now_ms < rec.cooldown_until_ms {
                let mut retry_slot = None;
                let reissue = decide_issue(
                    stored.clone(),
                    &purpose,
                    &target,
                    ResolvedIssueOptions {
                        ttl: Duration::from_secs(30),
                        cooldown: Duration::from_secs(30),
                        max_attempts,
                        format: OtpFormat::Numeric { len: 6 },
                        case_insensitive: false,
                        metadata: None,
                    },
                    &mut retry_slot,
                );
                assert!(
                    matches!(reissue.outcome, Err(OtpError::Cooldown { .. })),
                    "seed={seed}: reissue during locked cooldown must fail with Cooldown"
                );
                assert!(retry_slot.is_none());

                let replay = decide_verify(stored.clone(), &purpose, &target, &issued.code);
                assert!(
                    matches!(replay.outcome, Err(OtpError::NotFound)),
                    "seed={seed}: verifying original code after lock must fail with NotFound"
                );
                assert!(
                    matches!(replay.mutation, OtpStoreMutation::Keep),
                    "seed={seed}: locked record must be kept during active cooldown"
                );
            }
        } else {
            panic!("seed={seed}: locked record with >=10s cooldown must remain stored");
        }
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn otp_conflicting_store_decisions_never_overwrite_the_newer_record() {
    use crate::auth::otp::{
        CacheOtpStore, OtpRecord, OtpStore, OtpStoreDecision, OtpStoreMutation,
    };
    use crate::cache::Cache;
    use crate::proptest_support::Rng;

    let mut running = boot_with_cache().await;
    let cache = running.require_state::<Cache>().unwrap();
    let store = CacheOtpStore::new(cache.clone(), "test:otp:conflict");
    let other = CacheOtpStore::new(cache, "test:otp:conflict");
    let ttl = Duration::from_secs(60);
    let mut rng = Rng::new(0x8e16_2408);
    for index in 0..48 {
        let key = format!("case-{index}-{}", rng.ident(1, 8));
        let at = kxed_utils::time::now_unix_ms_i64();
        let original = OtpRecord {
            purpose: "test".into(),
            target: key.clone(),
            code_hash: "0".repeat(64),
            salt: "1".repeat(32),
            case_insensitive: false,
            attempts: rng.range(0, 3) as u32,
            max_attempts: 5,
            metadata: None,
            issued_at_ms: at,
            expires_at_ms: at + 60_000,
            cooldown_until_ms: at,
        };
        store.save(&key, original.clone(), ttl).await.unwrap();
        let mut updated = original.clone();
        updated.metadata = Some(serde_json::json!(rng.ident(2, 24)));
        let winner = rng.bool().then_some(updated);
        let delete = rng.bool();
        let result = store
            .transact(
                &key,
                Box::new(|current| {
                    assert_eq!(current.as_ref(), Some(&original));
                    tokio::task::block_in_place(|| {
                        tokio::runtime::Handle::current().block_on(async {
                            match &winner {
                                Some(record) => {
                                    other.save(&key, record.clone(), ttl).await.unwrap()
                                }
                                None => other.delete(&key).await.unwrap(),
                            }
                        })
                    });
                    let mutation = if delete {
                        OtpStoreMutation::Delete
                    } else {
                        let mut record = original.clone();
                        record.attempts += 1;
                        OtpStoreMutation::Save { record, ttl }
                    };
                    OtpStoreDecision {
                        mutation,
                        outcome: Ok(current),
                    }
                }),
            )
            .await;
        assert!(
            matches!(result, Err(OtpError::Busy)),
            "{key}, delete={delete}"
        );
        assert_eq!(store.load(&key).await.unwrap(), winner);
    }
    running.shutdown().await.unwrap();
}
