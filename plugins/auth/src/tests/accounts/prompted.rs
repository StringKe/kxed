//! 破坏性 `auth` 命令的 `target` 把解析到的账户 id 写回 `--id`：确认提示停留期间那一行被删掉、同名账户被新建，
//! `run` 仍按提示里的 id 执行，以 404 结束且不碰新账户。`auth user password` 在读 stdin 之前就按这个 id 解析，同样在这里结束。

use super::commands::{registration, username};
use super::{account_id, accounts, password, unique};
use kxed_core::testing::RunningPluginHarness;

pub(super) async fn contract(running: &RunningPluginHarness) {
    let ctx = running.app().clone();
    let accounts = accounts(running);
    let paths: [&[&str]; 3] = [
        &["auth", "user", "password"],
        &["auth", "user", "disable"],
        &["auth", "totp", "reset"],
    ];
    for path in paths {
        let name = unique("pia");
        let first = accounts.register(&name, password()).await.unwrap();
        let first = account_id(&first.subject);
        // 再开一个账户：SQLite 删掉最大的 id 后会把它发给下一行，重建的同名账户不能拿回被删的 id。
        let filler = unique("filler");
        accounts.register(&filler, password()).await.unwrap();
        let registration = registration(path);
        let mut parsed = (registration.parse)(&username(&name)).unwrap();
        (registration.check)(&*parsed, &ctx).await.unwrap();
        let shown = (registration.target)(&mut *parsed, &ctx).await.unwrap();
        assert_eq!(shown, Some(format!("user {first} {name:?}")), "{path:?}");

        assert!(accounts.delete_user(first).await.unwrap());
        let second = accounts.register(&name, password()).await.unwrap();
        let gone = (registration.run)(parsed, ctx.clone()).await.unwrap_err();
        assert_eq!(gone.status().as_u16(), 404, "{path:?}");
        assert!(
            gone.to_string().contains(&format!("id {first}")),
            "{path:?}: {gone}"
        );
        let kept = accounts.find_by_id(account_id(&second.subject)).await;
        assert!(!kept.unwrap().unwrap().disabled, "{path:?}");
        assert!(accounts.login(&name, password()).await.is_ok(), "{path:?}");
    }
}
