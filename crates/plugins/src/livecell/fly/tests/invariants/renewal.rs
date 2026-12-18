use super::super::sso_sliding_expiry::shared_key;
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, StatelessSsoRuntime};
use crate::livecell::FlySsoConfig;
use crate::proptest_support::run_cases;
use kxed_core::GuardName;
use std::time::Duration;

#[test]
fn renewal_extends_only_the_idle_window_at_half_time() {
    run_cases(64, 0xc869_dc6c, |rng, seed| {
        let idle = rng.range(8, 7 * 86_400);
        let lifetime = idle + rng.range(1, idle * 2);
        let sso = FlySsoConfig::enabled()
            .with_stateless(true)
            .with_shared_key(shared_key())
            .with_stateless_idle_ttl(Duration::from_secs(idle as u64))
            .with_stateless_max_lifetime(Duration::from_secs(lifetime as u64));
        let rt = StatelessSsoRuntime::from_config(
            &sso,
            GuardName::new("user").unwrap(),
            false,
            Duration::from_secs(3600),
        )
        .unwrap();
        let start = 1_800_000_000_i64;
        let expiry = start + idle as i64;
        let limit = start + lifetime as i64;
        let mut initial = StatelessSsoClaims::new(rng.ident(1, 16), start, expiry)
            .with_session_id(rng.ident(1, 16))
            .with_tenant(rng.ident(1, 16))
            .with_roles([rng.ident(1, 16)]);
        if rng.bool() {
            initial = initial.with_abs_exp(limit);
        }
        let threshold = expiry - (idle / 2) as i64;
        assert!(
            rt.renewal_claims(&initial, threshold - 1).is_none(),
            "seed {seed}"
        );
        for now in [threshold, threshold + 1, expiry - 1] {
            let mut expected = initial.clone();
            expected.exp = (now + idle as i64).min(limit);
            expected.abs_exp = Some(limit);
            expected.renewed_at = Some(now);
            assert_eq!(
                rt.renewal_claims(&initial, now).as_ref(),
                Some(&expected),
                "seed {seed}"
            );
            assert!(rt.renewal_claims(&expected, now).is_none(), "seed {seed}");
            let ticket = rt.seal(&expected).unwrap();
            assert_eq!(
                rt.unseal(&ticket, expected.exp - 1).as_ref(),
                Some(&expected),
                "seed {seed}"
            );
            assert!(rt.unseal(&ticket, expected.exp).is_none(), "seed {seed}");
        }
    });
}
