use super::Orders;
use crate::db::{self, Db};
use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::plugins::livecell::fly::seaorm::account::{PasswordParams, TotpKey};
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind, ResourceOperation};
use kxed::plugins::livecell::sdui::{Locale, TableQuery, Viewer};
use kxed::plugins::livecell::FlyAccounts;
use kxed::serde_json::{json, Value};
use std::future::Future;
use std::sync::Arc;

fn block_on<F: Future>(future: F) -> F::Output {
    kxed::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

/// 订单规则只依赖成员角色；最小 argon2 参数让建账户不拖慢用例。
async fn fixture() -> (Orders, People) {
    let db: Db = db::memory().await;
    let key = TotpKey::from_hex(TOTP_KEY).unwrap();
    let params = PasswordParams::new(8, 1, 1, None).unwrap();
    let accounts = SeaOrmAccountService::new(db.clone(), key, "kxed-fly-tenant")
        .await
        .unwrap()
        .password_params(params)
        .unwrap();
    for (id, name) in crate::seed::TENANTS {
        accounts.create_tenant(id, name).await.unwrap();
    }
    let mut ids = Vec::new();
    for (username, tenant, role) in [
        ("alice", "acme", "admin"),
        ("bob", "acme", "member"),
        ("carol", "globex", "admin"),
        ("erin", "acme", "member"),
    ] {
        let account = NewAccount {
            username,
            display_name: username,
            password: "orders-test-password",
        };
        let id = accounts.create_user(account).await.unwrap();
        accounts.add_member(id, tenant, role).await.unwrap();
        ids.push(id.to_string());
    }
    let [alice, bob, carol, erin] = ids.try_into().unwrap();
    let people = People {
        alice,
        bob,
        carol,
        erin,
    };
    let accounts = FlyAccounts::new("/account", "/t/{tenant}/orders", accounts).unwrap();
    (Orders::new(db, Arc::new(accounts)).unwrap(), people)
}

struct People {
    alice: String,
    bob: String,
    carol: String,
    erin: String,
}

fn viewer(subject: &str, tenant: &str) -> Viewer {
    Viewer::authenticated(subject.to_owned()).with_tenant(tenant.to_owned())
}

fn order(reference: &str, title: &str, amount: i64) -> Value {
    json!({"reference": reference, "title": title, "amount": amount})
}

async fn total(orders: &Orders, viewer: &Viewer) -> u64 {
    let page = orders
        .records(viewer)
        .load(&TableQuery::new())
        .await
        .expect("orders page");
    assert!(page
        .records()
        .iter()
        .all(|record| record.value()["id"].is_i64()));
    page.total().expect("orders total")
}

#[test]
fn members_change_only_their_own_rows_and_admins_change_every_row_in_their_tenant() {
    block_on(async {
        let (orders, people) = fixture().await;
        let (alice, bob, erin) = (
            viewer(&people.alice, "acme"),
            viewer(&people.bob, "acme"),
            viewer(&people.erin, "acme"),
        );
        let alices = orders
            .create(&alice, &order("A-1", "Alice order", 10))
            .await
            .unwrap();
        let bobs = orders
            .create(&bob, &order("B-1", "Bob order", 20))
            .await
            .unwrap();

        let refused = orders
            .update(&bob, &alices, &order("A-1", "Taken over", 99))
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ResourceErrorKind::Denied);
        assert_eq!(
            orders.delete(&bob, &alices).await.unwrap_err().kind(),
            ResourceErrorKind::Denied
        );
        let kept = orders.find(&alice, &alices).await.unwrap();
        assert_eq!(
            (kept["title"].as_str(), kept["amount"].as_i64()),
            (Some("Alice order"), Some(10))
        );

        let bob_on_alices = orders.access(&bob, Some(&alices)).await.unwrap();
        assert!(bob_on_alices.allows(ResourceOperation::View));
        assert!(!bob_on_alices.allows(ResourceOperation::Update));
        assert!(orders
            .access(&bob, Some(&bobs))
            .await
            .unwrap()
            .allows(ResourceOperation::Update));
        assert!(!orders
            .access(&erin, Some(&bobs))
            .await
            .unwrap()
            .allows(ResourceOperation::Delete));

        orders
            .update(&bob, &bobs, &order("B-1", "Bob edited", 21))
            .await
            .unwrap();
        orders
            .update(&alice, &bobs, &order("B-1", "Admin edited", 22))
            .await
            .unwrap();
        assert_eq!(
            orders.find(&bob, &bobs).await.unwrap()["title"],
            "Admin edited"
        );
        orders.delete(&alice, &bobs).await.unwrap();
        assert_eq!(total(&orders, &alice).await, 1);
    });
}

#[test]
fn rows_of_another_tenant_do_not_exist_for_any_operation() {
    block_on(async {
        let (orders, people) = fixture().await;
        let (alice, carol) = (
            viewer(&people.alice, "acme"),
            viewer(&people.carol, "globex"),
        );
        let acme = orders
            .create(&alice, &order("A-1", "Acme order", 10))
            .await
            .unwrap();
        orders
            .create(&carol, &order("G-1", "Globex order", 30))
            .await
            .unwrap();

        assert_eq!(
            orders.find(&carol, &acme).await.unwrap_err().kind(),
            ResourceErrorKind::NotFound
        );
        assert_eq!(
            orders.access(&carol, Some(&acme)).await.unwrap_err().kind(),
            ResourceErrorKind::NotFound
        );
        assert_eq!(
            orders
                .update(&carol, &acme, &order("A-1", "Hijacked", 1))
                .await
                .unwrap_err()
                .kind(),
            ResourceErrorKind::NotFound
        );
        assert_eq!(
            orders.delete(&carol, &acme).await.unwrap_err().kind(),
            ResourceErrorKind::NotFound
        );
        assert_eq!(total(&orders, &carol).await, 1);
        assert_eq!(total(&orders, &alice).await, 1);
        assert_eq!(
            orders.find(&alice, &acme).await.unwrap()["title"],
            "Acme order"
        );
    });
}

#[test]
fn a_tenant_the_viewer_does_not_belong_to_grants_nothing() {
    block_on(async {
        let (orders, people) = fixture().await;
        let forged = viewer(&people.carol, "acme");
        assert!(!orders
            .access(&forged, None)
            .await
            .unwrap()
            .allows(ResourceOperation::List));
        assert_eq!(
            orders
                .create(&forged, &order("X-1", "Forged", 1))
                .await
                .unwrap_err()
                .kind(),
            ResourceErrorKind::Denied
        );
        let refused = orders
            .records(&forged)
            .load(&TableQuery::new())
            .await
            .unwrap_err();
        assert!(refused.is_denied());
        assert_eq!(total(&orders, &viewer(&people.alice, "acme")).await, 0);
    });
}

#[test]
fn resubmitting_the_same_reference_returns_the_existing_order() {
    block_on(async {
        let (orders, people) = fixture().await;
        let (alice, bob) = (viewer(&people.alice, "acme"), viewer(&people.bob, "acme"));
        let first = orders
            .create(&bob, &order("R-7", "Retry me", 5))
            .await
            .unwrap();
        assert_eq!(
            orders
                .create(&bob, &order("R-7", "Retry me", 5))
                .await
                .unwrap(),
            first
        );
        assert_eq!(
            orders
                .create(&bob, &order("R-7", "Different", 5))
                .await
                .unwrap_err()
                .kind(),
            ResourceErrorKind::Conflict
        );
        assert_eq!(
            orders
                .create(&alice, &order("R-7", "Retry me", 5))
                .await
                .unwrap_err()
                .kind(),
            ResourceErrorKind::Conflict
        );
        let too_much = orders
            .create(&bob, &order("R-8", "Too much", 1_000_001))
            .await
            .unwrap_err();
        assert_eq!(too_much.kind(), ResourceErrorKind::Invalid);
        assert_eq!(too_much.field(), Some("amount"));
        assert_eq!(total(&orders, &alice).await, 1);
    });
}

/// 输入框下的说明与服务端退回的文案写的是校验规则用的同一组上限，退回文案按页面语言显示。
#[test]
fn form_hints_and_service_failures_state_the_enforced_limits() {
    use super::form::{draft, MAX_AMOUNT, MAX_REFERENCE_CHARS, MAX_TITLE_CHARS};
    use crate::i18n::MESSAGES;
    let zh = Locale::parse("zh-CN").unwrap();
    let limits = [
        ("order-reference", MAX_REFERENCE_CHARS.to_string()),
        ("order-title", MAX_TITLE_CHARS.to_string()),
        ("order-amount", MAX_AMOUNT.to_string()),
    ];
    for locale in [Locale::en(), zh.clone()] {
        for (field, limit) in &limits {
            for key in [format!("{field}-hint"), format!("{field}-invalid")] {
                let message = MESSAGES.text(&locale, &key);
                assert!(message.contains(limit.as_str()), "{key}: {message}");
            }
        }
    }
    let rejected = draft(&json!({"reference": "A 1", "title": "t", "amount": 1})).unwrap_err();
    assert_eq!(rejected.field(), Some("reference"));
    assert_eq!(
        rejected.message(),
        MESSAGES.text(&Locale::en(), "order-reference-invalid")
    );
    assert_eq!(
        rejected.localized_message(&zh),
        MESSAGES.text(&zh, "order-reference-invalid")
    );
    let long_title = "t".repeat(MAX_TITLE_CHARS + 1);
    let rejected = draft(&json!({"reference": "A-1", "title": long_title, "amount": 1}));
    assert_eq!(rejected.unwrap_err().field(), Some("title"));
    let accepted = draft(&json!({"reference": "A-1", "title": "t", "amount": "7"})).unwrap();
    assert_eq!(accepted.amount, 7);
    assert_eq!(Orders::localized_plural_label(&zh), "订单");
}
