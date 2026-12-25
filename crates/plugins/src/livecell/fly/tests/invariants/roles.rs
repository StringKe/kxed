use crate::livecell::{FlyAccountPlugin, FlyAccounts};
use crate::proptest_support::run_cases;
use kxed_livecell::Text;
use kxed_livecell::fly::PanelAccess;
use std::sync::Arc;

#[test]
fn role_label_updates_are_local_and_only_replace_the_exact_key() {
    run_cases(64, 0xbfd7_5e65, |rng, seed| {
        let key = rng.ident(1, 16);
        let alias = key.to_ascii_uppercase();
        let original = Text::from(rng.ident(1, 12));
        let alternate = Text::from(format!("别名{}", rng.ident(1, 12)));
        let replacement = Text::from(format!("新名称{}", rng.ident(1, 12)));
        let accounts = Arc::new(FlyAccounts::deferred("/account", "/admin").unwrap());
        let app = FlyAccountPlugin::new(accounts.clone()).with_role_labels([
            (key.clone(), original.clone()),
            (alias.clone(), alternate.clone()),
        ]);
        let other = FlyAccountPlugin::new(app.accounts.clone())
            .with_role_labels([(key.clone(), replacement.clone())]);
        assert_eq!(accounts.role_label(&key), None, "seed {seed}");
        assert_eq!(app.accounts.role_label(&key), Some(original), "seed {seed}");
        assert_eq!(
            other.accounts.role_label(&key),
            Some(replacement),
            "seed {seed}"
        );
        assert_eq!(
            other.accounts.role_label(&alias),
            Some(alternate),
            "seed {seed}"
        );
        assert_eq!(
            other.accounts.role_label(&format!(" {key} ")),
            None,
            "seed {seed}"
        );
    });
}
