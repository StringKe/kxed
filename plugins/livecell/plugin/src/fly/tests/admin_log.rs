//! 用户管理页、成员页与 `fly` 运维命令的高权限写入成功后各记一条 target 为 `kxed::livecell::admin` 的事件：
//! 带来源、动作、对象账户与租户，页面另带操作者；被拒的写入不记，事件里没有密码。

use super::commands::{booted_with, run, scratch, signed_in, PASSWORD};
use crate::FlyAccounts;
use kxed_core::command::ParsedArgs;
use kxed_livecell::Viewer;
use kxed_livecell_fly::account::{ManagerGuard, Operators, TenantRole, TenantRoles};
use kxed_livecell_fly::{ActionTarget, ResourceContract};
use kxed_plugin_auth::AppCtxAuth;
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
    let configure = |plugin: crate::FlyDatabaseAccountPlugin| {
        let operators = Operators {
            tenant: "ops",
            roles: &["operator"],
        };
        plugin.with_roles::<Roles>().with_operators(operators)
    };
    let mut running = booted_with(&directory, configure).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let olivia = signed_in(&ctx, &accounts, "olivia").await;
    let operator: i64 = olivia.parse().unwrap();
    admin.add_member(operator, "ops", "operator").await.unwrap();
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
    let unguarded = ManagerGuard::AllowNone;
    admin
        .update_member(operator, "acme", "admin", unguarded)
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
    let provision = json!({"tenant_id": "initech", "tenant_name": "Initech", "username": "erin"});
    let page = ActionTarget::Page;
    users
        .run_action(&viewer, "provision_tenant", &page, &provision)
        .await
        .unwrap();
    let promote = json!({"role": "admin"});
    members
        .run_action(&tenant_admin, "change_role", &target, &promote)
        .await
        .unwrap();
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
    drop(subscriber);

    assert_eq!(
        events.summary(),
        [
            row("users_page", "user.disable", erin, ""),
            row("users_page", "tenant.provision", erin, "initech"),
            row("members_page", "member.update", erin, "acme"),
            row("command", "user.enable", erin, ""),
            row("command", "member.remove", erin, "acme"),
        ]
    );
    {
        let recorded = events.0.lock().unwrap();
        assert_eq!(recorded[0].get("operator"), Some(&operator.to_string()));
        assert_eq!(recorded[2].get("role").map(String::as_str), Some("admin"));
        assert_eq!(recorded[3].get("operator"), None);
        let text: Vec<Value> = recorded.iter().map(|fields| json!(fields)).collect();
        assert!(!json!(text).to_string().contains(PASSWORD));
    }

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
