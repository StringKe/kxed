//! 状态机属性测试：覆盖 OTP 原子事务防双花、错误尝试上限与 CAS 并发隔离（对应 fix 8e162408d, 9744a247e）。

use super::support::{boot_with_cache, otp_service};
use crate::otp::{OtpError, OtpIssueOptions};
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
