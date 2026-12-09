//! 破坏性 `fly` 命令的 `target` 把解析到的账户 id 写回 `--id`：确认提示停留期间那一行被删掉、同名账户被新建，`run` 仍按提示里的 id 执行，以 404 结束且不碰新账户。改密与迁入 TOTP 在读 stdin 之前就按这个 id 解析，同样在这里结束。

use super::commands::{booted, registration, scratch, PASSWORD};
use crate::livecell::FlyAccounts;
use kxed_core::command::ParsedArgs;
use kxed_core::StatusCode;
use kxed_livecell::fly::account::NewAccount;

fn account(username: &str) -> NewAccount<'_> {
    NewAccount {
        username,
        display_name: username,
        password: PASSWORD,
    }
}

#[tokio::test]
async fn confirmed_commands_act_on_the_account_shown_in_the_prompt() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let paths: [&[&str]; 5] = [
        &["fly", "user", "password"],
        &["fly", "user", "disable"],
        &["fly", "user", "delete"],
        &["fly", "totp", "import"],
        &["fly", "totp", "reset"],
    ];
    for (index, path) in paths.into_iter().enumerate() {
        let name = format!("prompted{index}");
        let first = admin.create_user(account(&name)).await.unwrap();
        // 再开一个账户，重建的同名账户不会拿回被删掉的那个 id。
        admin
            .create_user(account(&format!("filler{index}")))
            .await
            .unwrap();
        let registration = registration(path);
        let mut by_name = ParsedArgs::new();
        by_name.push("username", name.as_str());
        let mut parsed = (registration.parse)(&by_name).unwrap();
        (registration.check)(&*parsed, &ctx).await.unwrap();
        let shown = (registration.target)(&mut *parsed, &ctx).await.unwrap();
        assert_eq!(shown, Some(format!("user {first} {name:?}")), "{path:?}");

        admin.delete_user(first).await.unwrap();
        let second = admin.create_user(account(&name)).await.unwrap();
        let gone = (registration.run)(parsed, ctx.clone()).await.unwrap_err();
        assert_eq!(gone.status(), StatusCode::NOT_FOUND, "{path:?}");
        assert!(
            gone.to_string().contains(&format!("id {first}")),
            "{path:?}: {gone}"
        );
        let kept = admin.find_by_id(second).await.unwrap().unwrap();
        assert!(!kept.disabled, "{path:?}");
        assert_eq!(kept.identifier, name, "{path:?}");
    }

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
