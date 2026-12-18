use crate::livecell::FlyAccounts;
use crate::proptest_support::run_cases;

#[test]
fn custom_homes_remain_scoped_to_their_tenant_after_failed_updates() {
    run_cases(64, 0x6497_1475, |rng, seed| {
        let base = format!("/workspace/{}", rng.ident(1, 12));
        let template = format!("{base}/{{tenant}}/orders");
        let mut accounts = FlyAccounts::deferred("/account", &template).unwrap();
        let tenant = rng.ident(1, 24);
        let other = format!("{tenant}-ops");
        let path = format!("{base}/{tenant}/{}", rng.ident(1, 16));
        let default = format!("{base}/{other}/orders");
        accounts.set_tenant_login_home(&tenant, &path).unwrap();
        for invalid in [
            default.clone(),
            format!("{path}?tab={}", rng.range(1, 10)),
            format!("{path}/{{tenant}}"),
            format!("/other/{tenant}/orders"),
        ] {
            assert!(
                accounts.set_tenant_login_home(&tenant, &invalid).is_err(),
                "seed {seed}, {invalid}"
            );
            assert_eq!(accounts.home(Some(&tenant)), path, "seed {seed}");
            assert_eq!(accounts.home(Some(&other)), default, "seed {seed}");
        }
        assert_eq!(accounts.home(None), "/account/profile");
        let encoded = format!("租户 {tenant}/{}", rng.range(0, 99));
        let link = format!("{}?tab={other}#section", accounts.home(Some(&encoded)));
        assert_eq!(accounts.tenant_in_path(&link), Some(encoded), "seed {seed}");
    });
}
