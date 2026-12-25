use super::super::sso::MiniWork;
use crate::livecell::{FlyAccounts, LivecellPlugin};
use crate::proptest_support::run_cases;
use kxed_livecell::fly::{Panel, collect_shells};
use std::sync::Arc;

#[test]
fn the_deepest_matching_panel_wins_in_every_registration_order() {
    let runtime = LivecellPlugin::new().runtime();
    let access = Arc::new(FlyAccounts::deferred("/account", "/").unwrap());
    let ((), shells) = collect_shells(|| {
        for (id, base) in [("root", "/"), ("ops", "/ops"), ("logs", "/ops/logs")] {
            Panel::new(id, base, access.clone())
                .page("work", "Work", || MiniWork)
                .register(&runtime)
                .unwrap();
        }
    });
    assert_eq!(shells.len(), 3);
    run_cases(24, 0x1632_96db, |rng, seed| {
        let segment = rng.ident(1, 16);
        for rotation in 0..shells.len() {
            for reverse in [false, true] {
                let mut ordered = shells.clone();
                ordered.rotate_left(rotation);
                if reverse {
                    ordered.reverse();
                }
                let accounts = FlyAccounts::deferred("/account", "/ops/logs/work").unwrap();
                accounts.register_panel_shells(ordered);
                let resolve = |path: Option<&str>| accounts.resolve_panel_shell(path).unwrap().id;
                assert_eq!(resolve(None), "logs", "seed {seed}");
                for (path, expected) in [
                    (format!("/ops/logs/{segment}?tab={seed}"), "logs"),
                    (format!("/ops/logs-{segment}/work"), "ops"),
                    (format!("/ops-{segment}/logs"), "root"),
                ] {
                    assert_eq!(resolve(Some(&path)), expected, "seed {seed}, {path}");
                }
            }
        }
    });
}
