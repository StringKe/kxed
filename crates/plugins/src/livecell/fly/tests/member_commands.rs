//! `fly member remove` 的 `target` 把解析到的账户 id 写回 `--id`：确认提示停留期间同名账户被删掉重建，命令体仍按提示里的 id 执行，不碰新账户的成员关系；`--id` 直接选中按用户名查不到的那一行，`add`、`update` 与 `show` 同样收它。
//! `update` 与 `remove` 不让租户失去最后一个管理员：管理员角色缺省取 `with_roles` 登记的 `TenantRoles`，`--manager-role` 覆盖它，`--allow-no-manager` 才放行，没有登记也没写参数时是用法错误；登记之后 `add` 与 `update` 的 `--role` 只收登记的角色，没有登记时不限。

use super::commands::{booted, booted_with, registration, run, scratch, PASSWORD};
use crate::livecell::FlyAccounts;
use kxed_core::command::{ParsedArgs, USAGE_CODE};
use kxed_core::StatusCode;
use kxed_livecell::fly::account::{NewAccount, Operators, TenantRole, TenantRoles};

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
}

fn account(username: &str) -> NewAccount<'_> {
    NewAccount {
        username,
        display_name: username,
        password: PASSWORD,
    }
}

#[tokio::test]
async fn removing_a_member_acts_on_the_account_shown_in_the_prompt() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let first = admin.create_user(account("alice")).await.unwrap();
    admin
        .add_member_in_tenant(first, "acme", "member")
        .await
        .unwrap();
    // 再开一个账户，重建的 alice 不会拿回被删掉的那个 id。
    admin.create_user(account("zed")).await.unwrap();

    let path = ["fly", "member", "remove"];
    let registration = registration(&path);
    let mut by_name = ParsedArgs::new();
    by_name
        .push("tenant", "acme")
        .push("username", "alice")
        .push("manager_roles", "owner");
    let mut parsed = (registration.parse)(&by_name).unwrap();
    (registration.check)(&*parsed, &ctx).await.unwrap();
    let shown = (registration.target)(&mut *parsed, &ctx).await.unwrap();
    assert_eq!(shown, Some(format!("user {first} \"alice\"")));

    admin.delete_user(first).await.unwrap();
    let second = admin.create_user(account("alice")).await.unwrap();
    assert_ne!(second, first);
    admin
        .add_member_in_tenant(second, "acme", "member")
        .await
        .unwrap();
    let gone = (registration.run)(parsed, ctx.clone()).await.unwrap_err();
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    assert!(gone.to_string().contains(&format!("id {first}")), "{gone}");
    let kept = admin.find_role_in_tenant(second, "acme").await.unwrap();
    assert_eq!(kept.as_deref(), Some("member"));

    let mut by_id = ParsedArgs::new();
    by_id
        .push("tenant", "acme")
        .push("id", second.to_string())
        .push("manager_roles", "owner");
    let removed = run(&ctx, &path, &by_id).await.unwrap();
    assert_eq!(removed.to_json()["user"], second);
    assert_eq!(
        admin.find_role_in_tenant(second, "acme").await.unwrap(),
        None
    );
    let again = run(&ctx, &path, &by_id).await.unwrap_err();
    assert!(
        again.to_string().contains("not a member of tenant acme"),
        "{again}"
    );

    // add、update 与 show 同样收 `--id`；角色不同时报错给出的改法也按 `--id` 与 `--role` 写。
    let with_role = |role: &str| {
        let mut args = ParsedArgs::new();
        args.push("tenant", "acme")
            .push("role", role)
            .push("id", second.to_string());
        args
    };
    let added = run(&ctx, &["fly", "member", "add"], &with_role("owner")).await;
    assert_eq!(added.unwrap().to_json()["added"], true);
    let member = with_role("member");
    let differs = run(&ctx, &["fly", "member", "add"], &member).await;
    let differs = differs.unwrap_err();
    assert_eq!(differs.code(), Some("fly_role_conflict"));
    let fix = format!("fly member update acme --id {second} --role member`");
    assert!(differs.to_string().contains(&fix), "{differs}");
    // 没有 `with_roles` 登记，命令不知道哪些是管理员角色：不猜，以用法错误结束，也不改角色。
    let unguarded = run(&ctx, &["fly", "member", "update"], &member).await;
    let unguarded = unguarded.unwrap_err();
    assert_eq!(unguarded.code(), Some(USAGE_CODE));
    assert!(
        unguarded.to_string().contains("--manager-role"),
        "{unguarded}"
    );
    let mut guarded = member.clone();
    guarded.push("manager_roles", "owner");
    let last = run(&ctx, &["fly", "member", "update"], &guarded).await;
    assert_eq!(last.unwrap_err().code(), Some("fly_last_manager_conflict"));
    let shown = run(&ctx, &["fly", "member", "show"], &by_id).await.unwrap();
    assert_eq!(shown.to_json()["role"], "owner");
    let mut forced = member.clone();
    forced.set_flag("allow_no_manager");
    let updated = run(&ctx, &["fly", "member", "update"], &forced).await;
    assert_eq!(updated.unwrap().to_json()["updated"], true);
    let shown = run(&ctx, &["fly", "member", "show"], &by_id).await.unwrap();
    assert_eq!(shown.to_json()["role"], "member");
    let unregistered = accounts.manager_guard().unwrap_err();
    assert_eq!(unregistered.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(unregistered.code(), Some("fly_roles_not_registered"));

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 登记了 `with_roles` 时 `add` 与 `update` 的 `--role` 只收登记的角色，运维租户另收运维角色：写错大小写或在业务租户里给运维角色时以 64 结束并列出可选值，什么都不改。handler 经 `manager_guard` 取同一份管理员角色。
#[tokio::test]
async fn registered_roles_limit_the_role_option() {
    let directory = scratch();
    let operators = Operators::in_tenant("ops", ["operator"]);
    let registered = |plugin: crate::livecell::FlyDatabaseAccountPlugin| {
        plugin.with_roles::<Roles>().with_operators(operators)
    };
    let mut running = booted_with(&directory, registered).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("ops", "Operations").await.unwrap();
    let bob = admin.create_user(account("bob")).await.unwrap();
    let args = |tenant: &str, role: &str| {
        let mut args = ParsedArgs::new();
        args.push("tenant", tenant)
            .push("username", "bob")
            .push("role", role);
        args
    };
    for verb in ["add", "update"] {
        let path = ["fly", "member", verb];
        let typo = run(&ctx, &path, &args("acme", "Admin")).await.unwrap_err();
        assert_eq!(typo.code(), Some(USAGE_CODE), "fly member {verb}");
        assert!(
            typo.to_string().contains("choose one of: admin, member"),
            "{typo}"
        );
        let elsewhere = run(&ctx, &path, &args("acme", "operator")).await;
        assert_eq!(elsewhere.unwrap_err().code(), Some(USAGE_CODE));
    }
    assert_eq!(admin.find_role_in_tenant(bob, "acme").await.unwrap(), None);
    let add = ["fly", "member", "add"];
    let ops = run(&ctx, &add, &args("ops", "Operator")).await.unwrap_err();
    let choices = "choose one of: admin, member, operator";
    assert!(ops.to_string().contains(choices), "{ops}");
    let ops = run(&ctx, &add, &args("ops", "operator")).await.unwrap();
    assert_eq!(ops.to_json()["role"], "operator");
    let added = run(&ctx, &add, &args("acme", "member")).await.unwrap();
    assert_eq!(added.to_json()["added"], true);
    let update = ["fly", "member", "update"];
    let promoted = run(&ctx, &update, &args("acme", "admin")).await.unwrap();
    assert_eq!(promoted.to_json()["updated"], true);
    assert_eq!(accounts.manager_guard().unwrap().managers(), ["admin"]);

    // handler 经 `FlyAdmin` 写入时按同一份登记核对：不是登记的角色是 422，什么都不写。
    let carol = admin.create_user(account("carol")).await.unwrap();
    let typo = admin
        .add_member_in_tenant(carol, "acme", "Admin")
        .await
        .unwrap_err();
    assert_eq!(typo.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(typo.code(), Some("fly_invalid_role"));
    assert_eq!(
        admin.find_role_in_tenant(carol, "acme").await.unwrap(),
        None
    );
    let typo = admin.update_member_in_tenant(bob, "acme", "Member").await;
    assert_eq!(typo.unwrap_err().code(), Some("fly_invalid_role"));

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// `fly member list` 只列这个租户的成员与角色，按账户 id 翻页，`next` 传回 `--after`；写错的租户 id 是带 code 的 404，不是空表。
#[tokio::test]
async fn members_are_listed_per_tenant_page_by_page() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("globex", "Globex").await.unwrap();
    let alice = admin.create_user(account("alice")).await.unwrap();
    let bob = admin.create_user(account("bob")).await.unwrap();
    let carol = admin.create_user(account("carol")).await.unwrap();
    admin
        .add_member_in_tenant(alice, "acme", "admin")
        .await
        .unwrap();
    admin
        .add_member_in_tenant(bob, "acme", "member")
        .await
        .unwrap();
    admin
        .add_member_in_tenant(carol, "globex", "admin")
        .await
        .unwrap();

    let path = ["fly", "member", "list"];
    let mut first = ParsedArgs::new();
    first.push("tenant", "acme").push("limit", "1");
    let page = run(&ctx, &path, &first).await.unwrap().to_json();
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["user"], alice);
    assert_eq!(page["items"][0]["role"], "admin");
    assert_eq!(page["next"], alice.to_string());
    let mut rest = ParsedArgs::new();
    rest.push("tenant", "acme")
        .push("after", alice.to_string())
        .push("limit", "64");
    let page = run(&ctx, &path, &rest).await.unwrap().to_json();
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "carol is a member of globex only: {page}");
    assert_eq!(items[0]["username"], "bob");
    assert_eq!(items[0]["role"], "member");
    assert!(page["next"].is_null(), "{page}");

    let mut missing = ParsedArgs::new();
    missing.push("tenant", "initech").push("limit", "64");
    let error = run(&ctx, &path, &missing).await.unwrap_err();
    assert_eq!(error.status(), StatusCode::NOT_FOUND);
    assert_eq!(error.code(), Some("fly_tenant_not_found"));

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 角色只能经 `--role` 给出：位置参数只有租户与账户，多写的位置参数在解析时被拒绝，不会落到别的字段上。
#[test]
fn the_member_role_is_a_named_option() {
    for verb in ["add", "update"] {
        let registration = registration(&["fly", "member", verb]);
        let positional: Vec<_> = registration
            .args
            .iter()
            .filter(|arg| arg.long.is_none())
            .map(|arg| arg.name)
            .collect();
        assert_eq!(positional, ["tenant", "username"], "fly member {verb}");
        let role = registration
            .args
            .iter()
            .find(|arg| arg.name == "role")
            .unwrap();
        assert_eq!(role.long, Some("role"), "fly member {verb}");
        assert!(role.required, "fly member {verb}");

        let mut without_role = ParsedArgs::new();
        without_role
            .push("tenant", "acme")
            .push("username", "alice")
            .set_flag("allow_no_manager");
        assert!(
            (registration.parse)(&without_role).is_err(),
            "fly member {verb}"
        );
    }
}

/// 登记了 `with_roles` 时不写参数就按其中的管理员角色判定：唯一的 admin 降级以 409 拒绝，移出普通成员照常生效，`--manager-role` 覆盖登记的角色。
#[tokio::test]
async fn registered_roles_guard_member_changes_by_default() {
    let directory = scratch();
    let mut running = booted_with(&directory, |plugin| plugin.with_roles::<Roles>()).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let alice = admin.create_user(account("alice")).await.unwrap();
    let bob = admin.create_user(account("bob")).await.unwrap();
    admin
        .add_member_in_tenant(alice, "acme", "admin")
        .await
        .unwrap();
    admin
        .add_member_in_tenant(bob, "acme", "member")
        .await
        .unwrap();

    let named = |username: &str| {
        let mut args = ParsedArgs::new();
        args.push("tenant", "acme").push("username", username);
        args
    };
    let mut demote = named("alice");
    demote.push("role", "member");
    let last = run(&ctx, &["fly", "member", "update"], &demote).await;
    let last = last.unwrap_err();
    assert_eq!(last.status(), StatusCode::CONFLICT);
    assert_eq!(last.code(), Some("fly_last_manager_conflict"));
    assert!(last.to_string().contains("holding admin"), "{last}");
    assert_eq!(
        admin
            .find_role_in_tenant(alice, "acme")
            .await
            .unwrap()
            .as_deref(),
        Some("admin")
    );
    let mut overridden = demote.clone();
    overridden.push("manager_roles", "owner");
    let updated = run(&ctx, &["fly", "member", "update"], &overridden).await;
    assert_eq!(updated.unwrap().to_json()["updated"], true);
    let removed = run(&ctx, &["fly", "member", "remove"], &named("bob")).await;
    assert_eq!(removed.unwrap().to_json()["removed"], true);
    assert_eq!(admin.find_role_in_tenant(bob, "acme").await.unwrap(), None);

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 管理员角色缺省取登记的 `TenantRoles`，两个参数都可以不写；`--allow-no-manager` 与 `--manager-role` 互斥。
#[test]
fn member_changes_name_the_manager_roles_or_opt_out() {
    for verb in ["update", "remove"] {
        let registration = registration(&["fly", "member", verb]);
        let roles = registration
            .args
            .iter()
            .find(|arg| arg.name == "manager_roles");
        assert_eq!(
            roles.unwrap().long,
            Some("manager-role"),
            "fly member {verb}"
        );
        let opt_out = registration
            .args
            .iter()
            .find(|arg| arg.name == "allow_no_manager");
        assert_eq!(opt_out.unwrap().conflicts_with, ["manager_roles"]);
        let args = |given: Option<&str>| {
            let mut args = ParsedArgs::new();
            args.push("tenant", "acme").push("username", "alice");
            if verb == "update" {
                args.push("role", "member");
            }
            match given {
                Some("allow_no_manager") => args.set_flag("allow_no_manager"),
                Some(_) => args.push("manager_roles", "admin"),
                None => &mut args,
            };
            args
        };
        for given in [None, Some("manager_roles"), Some("allow_no_manager")] {
            assert!(
                (registration.parse)(&args(given)).is_ok(),
                "fly member {verb} {given:?}"
            );
        }
    }
}
