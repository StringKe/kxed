//! `FlyAccountPlugin` 全部变更类 CLI 命令的 `--dry-run` 参数声明与零副作用单测。

use kxed_core::command::command_registrations;

#[test]
fn every_mutating_fly_command_declares_dry_run_flag() {
    let paths: &[&[&str]] = &[
        &["fly", "tenant", "create"],
        &["fly", "user", "create"],
        &["fly", "user", "password"],
        &["fly", "user", "disable"],
        &["fly", "user", "enable"],
        &["fly", "user", "delete"],
        &["fly", "member", "add"],
        &["fly", "member", "update"],
        &["fly", "member", "remove"],
        &["fly", "totp", "import"],
        &["fly", "totp", "reset"],
        &["fly", "totp", "rekey"],
    ];
    for path in paths {
        let reg = command_registrations()
            .into_iter()
            .find(|reg| reg.path == *path)
            .unwrap_or_else(|| panic!("{path:?} is declared"));
        assert!(
            reg.args.iter().any(|arg| arg.long == Some("dry-run")),
            "{path:?} must declare --dry-run"
        );
    }
}

#[cfg(all(
    feature = "livecell-fly-seaorm",
    feature = "seaorm-migration",
    feature = "seaorm-sqlite"
))]
mod seaorm_dry_run {
    use crate::livecell::{AppCtxLivecell, FlyAccountPlugin};
    use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
    use crate::seaorm::{MigrationLock, SeaOrmPlugin};
    use kxed_core::command::{Output, ParsedArgs, command_registrations};
    use kxed_core::testing::{PluginHarness, RunningPluginHarness};
    use kxed_core::{AppCtx, AppErr, StatusCode};
    use kxed_livecell::fly::account::NewAccount;
    use kxed_livecell::fly::seaorm::AccountTables;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::UNIX_EPOCH;

    const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn test_tables() -> AccountTables {
        AccountTables::with_prefix("test_dry").unwrap()
    }

    struct Migrator;

    impl MigratorTrait for Migrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            FlyAccountPlugin::migrations(test_tables())
        }
    }

    async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
        let reg = command_registrations()
            .into_iter()
            .find(|r| r.path == path)
            .unwrap_or_else(|| panic!("{path:?} is declared"));
        let parsed = (reg.parse)(args).unwrap();
        (reg.check)(&*parsed, ctx).await?;
        (reg.run)(parsed, ctx.clone()).await
    }

    fn dry_args(pairs: &[(&'static str, &str)]) -> ParsedArgs {
        let mut args = ParsedArgs::new();
        for &(k, v) in pairs {
            args.push(k, v);
        }
        args.set_flag("dry_run");
        args
    }

    fn scratch() -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kxed-fly-dry-{}-{}-{}",
            std::process::id(),
            UNIX_EPOCH.elapsed().unwrap().as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    async fn boot(dir: &std::path::Path) -> RunningPluginHarness {
        let url = format!("sqlite://{}?mode=rwc", dir.join("fly.sqlite").display());
        let plugin =
            FlyAccountPlugin::seaorm("/account", "/t/{tenant}/admin", test_tables()).unwrap();
        let running = PluginHarness::new()
            .config_override("database.url", url.as_str())
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .config_override("auth.password.hash_memory_kib", 8)
            .config_override("auth.password.hash_iterations", 1)
            .config_override("auth.password.hash_parallelism", 1)
            .plugin(
                SeaOrmPlugin::new()
                    .migrate::<Migrator>(MigrationLock::new("kxed.fly.dry_run.tests")),
            )
            .bundle(plugin)
            .boot()
            .await
            .unwrap();
        running
            .app()
            .fly_accounts()
            .unwrap()
            .admin()
            .unwrap()
            .create_tenant("acme", "Acme")
            .await
            .unwrap();
        running
    }

    #[tokio::test]
    async fn fly_commands_dry_run_preview_accurately_with_zero_mutations() {
        let dir = scratch();
        let mut running = boot(&dir).await;
        let ctx = running.app();
        let accounts = ctx.fly_accounts().unwrap();
        let admin = accounts.admin().unwrap();

        // 1. fly tenant create --dry-run（新建、幂等同名、异名冲突）
        let out = run(
            ctx,
            &["fly", "tenant", "create"],
            &dry_args(&[("tenant", "beta"), ("name", "Beta")]),
        )
        .await
        .unwrap();
        assert_eq!(
            out.to_json(),
            json!({ "dry_run": true, "action": "would_create", "tenant": "beta", "name": "Beta", "would_create": true })
        );
        assert!(admin.find_tenant("beta").await.unwrap().is_none());

        let same = run(
            ctx,
            &["fly", "tenant", "create"],
            &dry_args(&[("tenant", "acme"), ("name", "Acme")]),
        )
        .await
        .unwrap();
        assert_eq!(same.to_json()["would_create"], false);

        let conflict = run(
            ctx,
            &["fly", "tenant", "create"],
            &dry_args(&[("tenant", "acme"), ("name", "Other")]),
        )
        .await
        .unwrap_err();
        assert_eq!(conflict.code(), Some("fly_tenant_name_conflict"));

        // 2. fly user create --dry-run（跳过密码输入，不建号）
        let out = run(
            ctx,
            &["fly", "user", "create"],
            &dry_args(&[("username", "alice"), ("display_name", "Alice")]),
        )
        .await
        .unwrap();
        assert_eq!(
            out.to_json(),
            json!({ "dry_run": true, "action": "would_create", "username": "alice", "display_name": "Alice" })
        );
        assert!(admin.find_by_username("alice").await.unwrap().is_none());

        // 真实建 alice 并加入 acme 担任 admin，再建 bob 不加租户
        let alice_id = admin
            .create_user(NewAccount {
                username: "alice",
                display_name: "Alice",
                password: "fly-command-password",
            })
            .await
            .unwrap();
        admin
            .add_member_in_tenant(alice_id, "acme", "admin")
            .await
            .unwrap();
        let bob_id = admin
            .create_user(NewAccount {
                username: "bob",
                display_name: "Bob",
                password: "fly-command-password",
            })
            .await
            .unwrap();
        admin
            .import_totp(alice_id, b"12345678901234567890")
            .await
            .unwrap();

        // 3. fly user password / disable / enable / delete --dry-run
        for (verb, action) in [
            ("password", "would_reset_password"),
            ("disable", "would_disable"),
            ("enable", "would_enable"),
            ("delete", "would_delete"),
        ] {
            let out = run(
                ctx,
                &["fly", "user", verb],
                &dry_args(&[("username", "alice")]),
            )
            .await
            .unwrap();
            assert_eq!(out.to_json()["dry_run"], true);
            assert_eq!(out.to_json()["action"], action);
        }
        let alice = admin.find_by_id(alice_id).await.unwrap().unwrap();
        assert!(!alice.disabled);

        // 4. fly member add / update / remove --dry-run
        let out = run(
            ctx,
            &["fly", "member", "add"],
            &dry_args(&[("tenant", "acme"), ("username", "bob"), ("role", "member")]),
        )
        .await
        .unwrap();
        assert_eq!(out.to_json()["action"], "would_add_member");
        assert_eq!(out.to_json()["would_add"], true);
        assert!(
            admin
                .find_role_in_tenant(bob_id, "acme")
                .await
                .unwrap()
                .is_none()
        );

        // 唯一管理员降级在 --dry-run 下也被 last-manager 守卫拦住
        let last_mgr = run(
            ctx,
            &["fly", "member", "update"],
            &dry_args(&[
                ("tenant", "acme"),
                ("username", "alice"),
                ("role", "member"),
                ("manager_roles", "admin"),
            ]),
        )
        .await
        .unwrap_err();
        assert_eq!(last_mgr.status(), StatusCode::CONFLICT);
        assert_eq!(last_mgr.code(), Some("fly_last_manager_conflict"));

        let mut allow_update = dry_args(&[
            ("tenant", "acme"),
            ("username", "alice"),
            ("role", "member"),
        ]);
        allow_update.set_flag("allow_no_manager");
        let out = run(ctx, &["fly", "member", "update"], &allow_update)
            .await
            .unwrap();
        assert_eq!(out.to_json()["action"], "would_update_member");
        assert_eq!(out.to_json()["would_update"], true);
        assert_eq!(
            admin
                .find_role_in_tenant(alice_id, "acme")
                .await
                .unwrap()
                .as_deref(),
            Some("admin")
        );

        let mut allow_remove = dry_args(&[("tenant", "acme"), ("username", "alice")]);
        allow_remove.set_flag("allow_no_manager");
        let out = run(ctx, &["fly", "member", "remove"], &allow_remove)
            .await
            .unwrap();
        assert_eq!(out.to_json()["action"], "would_remove_member");
        assert_eq!(
            admin
                .find_role_in_tenant(alice_id, "acme")
                .await
                .unwrap()
                .as_deref(),
            Some("admin")
        );

        // 5. fly totp import / reset / rekey --dry-run
        let out = run(
            ctx,
            &["fly", "totp", "import"],
            &dry_args(&[("username", "bob")]),
        )
        .await
        .unwrap();
        assert_eq!(out.to_json()["action"], "would_import_totp");
        assert!(
            !admin
                .find_by_id(bob_id)
                .await
                .unwrap()
                .unwrap()
                .totp_enabled
        );

        let out = run(
            ctx,
            &["fly", "totp", "reset"],
            &dry_args(&[("username", "alice")]),
        )
        .await
        .unwrap();
        assert_eq!(out.to_json()["action"], "would_reset_totp");
        assert!(
            admin
                .find_by_id(alice_id)
                .await
                .unwrap()
                .unwrap()
                .totp_enabled
        );

        let out = run(ctx, &["fly", "totp", "rekey"], &dry_args(&[]))
            .await
            .unwrap();
        assert_eq!(
            out.to_json(),
            json!({
                "dry_run": true,
                "action": "would_rekey_totp",
                "scanned_users": 2,
                "totp_accounts": 1
            })
        );

        running.shutdown().await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}
