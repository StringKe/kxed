//! 模拟期间成员页与用户管理页的 `kxed::livecell::admin` 日志：`actor` 是页面上被模拟的账户，`impersonator` 是真实操作者；不在模拟时没有 `impersonator`。

use super::pages::{member_with_auth, members_page, operator, users_page, TestAccountAuthorizer};
use super::{fixture, Fixture, PASSWORD};
use crate::fly::account::SharedAccountService;
use crate::fly::{ActionTarget, ResourceContract};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Dispatch, Event, Metadata, Subscriber};

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Fields>>>);

impl Logs {
    fn of(&self, action: &str) -> Fields {
        let entries = self.0.lock().unwrap();
        let found = entries
            .iter()
            .find(|fields| fields.get("action").map(String::as_str) == Some(action));
        found
            .cloned()
            .unwrap_or_else(|| panic!("no admin log for {action}: {entries:?}"))
    }
}

struct Collect<'a>(&'a mut Fields);

impl Visit for Collect<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "kxed::livecell::admin"
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::new();
        event.record(&mut Collect(&mut fields));
        self.0.lock().unwrap().push(fields);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// 常驻一个 dispatcher，并行的无订阅者测试就不会把 callsite 的 interest 缓存成 never。
static ANCHOR: LazyLock<Dispatch> = LazyLock::new(|| Dispatch::new(Logs::default()));

#[cfg(feature = "fly-sqlite")]
#[tokio::test(flavor = "current_thread")]
async fn sqlite_members_and_users_pages_log_the_impersonator() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let logs = Logs::default();
    let _guard = tracing::subscriber::set_default(logs.clone());
    LazyLock::force(&ANCHOR);
    let Fixture {
        accounts,
        alice,
        bob,
        carol,
        dave,
        ..
    } = fixture(&db).await;
    let accounts = Arc::new(accounts);
    let shared = SharedAccountService::new(accounts.clone());
    let (alice_id, carol_id) = (alice.to_string(), carol.to_string());

    let members = members_page(&shared);
    let impersonated =
        member_with_auth(&shared, alice, "acme").with_impersonator(carol_id.as_str());
    let removed = members
        .run_action(
            &impersonated,
            "remove",
            &ActionTarget::Record(dave),
            &Value::Null,
        )
        .await;
    removed.unwrap();
    let removal = logs.of("member.remove");
    assert_eq!(
        (removal["actor"].as_str(), removal["impersonator"].as_str()),
        (alice_id.as_str(), carol_id.as_str())
    );
    members
        .run_action(
            &member_with_auth(&shared, alice, "acme"),
            "remove",
            &ActionTarget::Record(bob),
            &Value::Null,
        )
        .await
        .unwrap();
    let own = logs.0.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        (own["action"].as_str(), own.get("impersonator")),
        ("member.remove", None),
        "{own:?}"
    );

    let users = users_page(&shared);
    let operator = operator(&accounts, alice)
        .await
        .with_impersonator(carol_id.as_str())
        .with_authorizer(TestAccountAuthorizer::shared(&shared));
    let erin = json!({"username": "erin", "password": PASSWORD});
    users.create(&operator, &erin).await.unwrap();
    let created = logs.of("user.create");
    assert_eq!(
        (created["actor"].as_str(), created["impersonator"].as_str()),
        (alice_id.as_str(), carol_id.as_str())
    );

    let tenants = crate::fly::account::TenantsResource::new(shared, "web");
    let tenant =
        json!({"id": "new-team", "name": "New team", "username": "erin", "role": "forged"});
    assert!(tenants.create(&operator, &tenant).await.is_err());
    assert!(!logs.0.lock().unwrap().iter().any(|entry| entry
        .get("action")
        .is_some_and(|action| action == "tenant.create")));
    tenants
        .with_initial_role("dispatch_lead")
        .create(&operator, &tenant)
        .await
        .unwrap();
    let created = logs.of("tenant.create");
    assert_eq!(created["tenant"], "new-team");
    assert_eq!(created["role"], "dispatch_lead");
    assert_eq!(created["impersonator"], carol_id);
    super::drop_tables(&db).await;
}
