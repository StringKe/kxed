//! 用户管理页、成员页、`fly` 运维命令与 handler 里的 `FlyAdmin` 授予或改变访问的写入成功后各记一条 target 为 `kxed::livecell::admin` 的事件：带来源、动作、对象账户、租户与角色，页面与经 `admin_for` 的 handler 另带 `actor`；被拒与没有写入的（已是成员、租户已存在）不记，事件里没有密码。

use super::commands::{booted, booted_with, run, scratch, signed_in, PASSWORD};
use crate::auth::AppCtxAuth;
use crate::livecell::{FlyAccounts, FlyActor};
use kxed_core::command::ParsedArgs;
use kxed_livecell::fly::account::{ManagerGuard, Operators, TenantRole, TenantRoles};
use kxed_livecell::fly::{ActionTarget, ResourceContract};
use kxed_livecell::Viewer;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Event, Metadata, Subscriber};

const TARGET: &str = "kxed::livecell::admin";

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
}

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<Fields>>>);

struct Collect<'a>(&'a mut Fields);

impl Visit for Collect<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

impl Subscriber for Events {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == TARGET
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::new();
        event.record(&mut Collect(&mut fields));
        self.0.lock().unwrap().push(fields);
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

impl Events {
    /// 每条事件的 (source, action, user, tenant)，没有的字段是空串。
    fn summary(&self) -> Vec<[String; 4]> {
        let field = |fields: &Fields, name: &str| fields.get(name).cloned().unwrap_or_default();
        let events = self.0.lock().unwrap();
        events
            .iter()
            .map(|fields| ["source", "action", "user", "tenant"].map(|name| field(fields, name)))
            .collect()
    }
}

fn row(source: &str, action: &str, user: i64, tenant: &str) -> [String; 4] {
    [source, action, user.to_string().as_str(), tenant].map(str::to_owned)
}

#[tokio::test]
async fn privileged_writes_leave_one_event_each() {
    let directory = scratch();
    let configure = |plugin: crate::livecell::FlyDatabaseAccountPlugin| {
        let operators = Operators::in_tenant("ops", ["operator"]);
        plugin
            .with_tenancy(crate::livecell::Tenancy::Multi)
            .with_roles::<Roles>()
            .with_operators(operators)
    };
    let mut running = booted_with(&directory, configure).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let olivia = signed_in(&ctx, &accounts, "olivia").await;
    let operator: i64 = olivia.parse().unwrap();
    admin
        .add_member_in_tenant(operator, "ops", "operator")
        .await
        .unwrap();
    let guard = ctx
        .auth_sessions()
        .unwrap()
        .sessions(&olivia)
        .await
        .unwrap()[0]
        .guard
        .clone();
    let viewer = Viewer::authenticated(olivia.as_str())
        .with_guard(guard.as_str())
        .with_tenant("ops");
    let erin: i64 = signed_in(&ctx, &accounts, "erin").await.parse().unwrap();
    let users = accounts.users_resource::<Roles>().unwrap();
    let members = accounts.members_resource::<Roles>().unwrap();
    let unguarded = admin.with_manager_guard(ManagerGuard::ALLOW_NONE);
    unguarded
        .update_member_in_tenant(operator, "acme", "admin")
        .await
        .unwrap();
    let tenant_admin = Viewer::authenticated(olivia.as_str())
        .with_guard(guard.as_str())
        .with_tenant("acme");

    let events = Events::default();
    let subscriber = tracing::subscriber::set_default(events.clone());
    kxed_core::testing::pin_callsite_interest();
    let target = ActionTarget::Record(erin);
    let wrong = json!({"current_password": "not the password"});
    assert!(users
        .run_action(&viewer, "disable", &target, &wrong)
        .await
        .is_err());
    let confirmed = json!({"current_password": PASSWORD});
    users
        .run_action(&viewer, "disable", &target, &confirmed)
        .await
        .unwrap();
    let tenants = accounts.tenants_resource::<Roles>().unwrap();
    let provision = json!({"id": "initech", "name": "Initech", "username": "erin"});
    tenants.create(&viewer, &provision).await.unwrap();
    let promote = json!({"role": "admin"});
    members
        .run_action(&tenant_admin, "change_role", &target, &promote)
        .await
        .unwrap();
    let account = json!({"username": "frank", "display_name": "", "password": PASSWORD});
    let frank = users.create(&viewer, &account).await.unwrap();
    let join = json!({"username": "frank", "role": "member"});
    members.create(&tenant_admin, &join).await.unwrap();
    assert!(members.create(&tenant_admin, &join).await.is_err());
    let mut enable = ParsedArgs::new();
    enable.push("id", erin.to_string());
    run(&ctx, &["fly", "user", "enable"], &enable)
        .await
        .unwrap();
    let mut remove = ParsedArgs::new();
    remove.push("tenant", "acme").push("id", erin.to_string());
    run(&ctx, &["fly", "member", "remove"], &remove)
        .await
        .unwrap();
    let mut tenant = ParsedArgs::new();
    tenant.push("tenant", "globex").push("name", "Globex");
    run(&ctx, &["fly", "tenant", "create"], &tenant)
        .await
        .unwrap();
    run(&ctx, &["fly", "tenant", "create"], &tenant)
        .await
        .unwrap();
    let mut add = ParsedArgs::new();
    add.push("tenant", "globex")
        .push("id", frank.to_string())
        .push("role", "member");
    run(&ctx, &["fly", "member", "add"], &add).await.unwrap();
    run(&ctx, &["fly", "member", "add"], &add).await.unwrap();
    let handler = accounts
        .admin_for(FlyActor::trusted_unchecked(operator))
        .unwrap();
    handler.set_disabled(frank, true).await.unwrap();
    assert!(handler
        .add_member_in_tenant(frank, "globex", "Admin")
        .await
        .is_err());
    drop(subscriber);

    assert_eq!(
        events.summary(),
        [
            row("users_page", "user.disable", erin, ""),
            row("tenants_page", "tenant.provision", erin, "initech"),
            row("members_page", "member.update", erin, "acme"),
            row("users_page", "user.create", frank, ""),
            row("members_page", "member.add", frank, "acme"),
            row("command", "user.enable", erin, ""),
            row("command", "member.remove", erin, "acme"),
            ["command", "tenant.create", "", "globex"].map(str::to_owned),
            row("command", "member.add", frank, "globex"),
            row("handler", "user.disable", frank, ""),
        ]
    );
    {
        let recorded = events.0.lock().unwrap();
        let role = |index: usize| recorded[index].get("role").map(String::as_str);
        assert_eq!(recorded[0].get("actor"), Some(&operator.to_string()));
        assert_eq!(role(1), Some("admin"));
        assert_eq!(role(2), Some("admin"));
        assert_eq!(role(4), Some("member"));
        assert_eq!(role(8), Some("member"));
        assert_eq!(recorded[5].get("actor"), None);
        assert_eq!(recorded[9].get("actor"), Some(&operator.to_string()));
        let text: Vec<Value> = recorded.iter().map(|fields| json!(fields)).collect();
        assert!(!json!(text).to_string().contains(PASSWORD));
    }

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 同时提交的两次建同一个租户，只有真正写入的那一次得到 `true` 并记一条 `tenant.create`。
#[tokio::test]
async fn concurrent_tenant_creation_is_recorded_once() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let events = Events::default();
    let subscriber = tracing::subscriber::set_default(events.clone());
    kxed_core::testing::pin_callsite_interest();
    let (first, second) = tokio::join!(
        admin.create_tenant("umbrella", "Umbrella"),
        admin.create_tenant("umbrella", "Umbrella")
    );
    drop(subscriber);
    let created = [first.unwrap(), second.unwrap()];
    assert_eq!(created.iter().filter(|created| **created).count(), 1);
    let recorded = ["handler", "tenant.create", "", "umbrella"].map(str::to_owned);
    assert_eq!(events.summary(), [recorded]);

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
