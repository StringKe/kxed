use super::Orders;
use crate::db::{self, Db};
use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::plugins::livecell::fly::seaorm::account::{PasswordParams, TotpKey};
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind, ResourceOperation};
use kxed::plugins::livecell::sdui::{Language, TableQuery, Viewer};
use kxed::plugins::livecell::FlyAccounts;
use kxed::serde_json::{json, Value};
use std::future::Future;
use std::sync::Arc;

mod links;
mod signup;
mod summary;
mod trash;

fn block_on<F: Future>(future: F) -> F::Output {
    kxed::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
/// 账户 plugin 不启动时 guard 没法从 `auth.default_guard` 解析出来，用例显式给出同一个名字。
const GUARD: &str = "user";

/// 订单规则只依赖成员角色；最小 argon2 参数让建账户不拖慢用例。
async fn fixture() -> (Orders, People) {
    let db: Db = db::memory().await;
    let key = TotpKey::from_hex(TOTP_KEY).unwrap();
    let params = PasswordParams::new(8, 1, 1, None).unwrap();
    let accounts = SeaOrmAccountService::new(db.clone(), key, "kxed-fly-tenant")
        .await
        .unwrap()
        .with_password_params(params);
    let accounts = Arc::new(accounts);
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
        service: accounts.clone(),
    };
    let accounts = FlyAccounts::new("/account", "/t/{tenant}/orders", accounts)
        .unwrap()
        .with_guard(GUARD)
        .unwrap();
    (Orders::new(db, Arc::new(accounts)).unwrap(), people)
}

struct People {
    alice: String,
    bob: String,
    carol: String,
    erin: String,
    /// `FlyAccounts` 背后的同一个 service，自助注册的用例直接调它的 `register`。
    service: Arc<SeaOrmAccountService>,
}

fn viewer(subject: &str, tenant: &str) -> Viewer {
    Viewer::authenticated(subject.to_owned())
        .with_guard(GUARD)
        .with_tenant(tenant.to_owned())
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
        assert!(refused.is_forbidden());
        // 另一套用户体系里 subject 恰好是 alice 的 id，也不是 acme 的管理员。
        let stranger = viewer(&people.alice, "acme").with_guard("shop");
        assert!(!orders
            .access(&stranger, None)
            .await
            .unwrap()
            .allows(ResourceOperation::List));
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

/// 输入框下的说明写的是校验规则用的同一组上限；服务端校验一次退回全部不合格的字段。
#[test]
fn form_hints_state_the_enforced_limits_and_the_service_returns_every_failing_field() {
    use super::form::{draft, MAX_AMOUNT, MAX_REFERENCE_CHARS, MAX_TITLE_CHARS};
    use crate::i18n::MESSAGES;
    let zh = Language::parse("zh-CN").unwrap();
    let limits = [
        ("order-reference-hint", MAX_REFERENCE_CHARS.to_string()),
        ("order-title-hint", MAX_TITLE_CHARS.to_string()),
        ("order-amount-hint", MAX_AMOUNT.to_string()),
        ("order-amount-invalid", MAX_AMOUNT.to_string()),
    ];
    for language in [Language::default(), zh.clone()] {
        for (key, limit) in &limits {
            let message = MESSAGES.text(&language, key);
            assert!(message.contains(limit.as_str()), "{key}: {message}");
        }
    }
    let viewer = Viewer::anonymous();
    let long_title = "t".repeat(MAX_TITLE_CHARS + 1);
    let both = json!({"reference": "A 1", "title": long_title, "amount": 1});
    let rejected = draft(&viewer, &both).unwrap_err();
    assert_eq!(rejected.kind(), ResourceErrorKind::Invalid);
    let fields: Vec<&str> = rejected.field_errors().keys().map(String::as_str).collect();
    assert_eq!(fields, ["reference", "title"]);
    let accepted = json!({"reference": "A-1", "title": "t", "amount": "7"});
    let accepted = draft(&viewer, &accepted).unwrap();
    assert_eq!(accepted.amount, 7);
    assert_eq!(Orders::localized_plural_label(&zh), "订单");
}

/// 金额带货币前缀、千分位与两位小数；列表里的金额列右对齐，运营上下核对时能按位比较。
/// 详情是两列的条目栅格，右对齐会把条目推到格子另一侧，所以与其他条目同样左对齐。
#[test]
fn amounts_render_with_currency_and_two_decimals_and_the_column_aligns_right() {
    use kxed::plugins::livecell::sdui::{MemoryRecords, TableState};
    let record =
        json!({"id": 1, "reference": "A-1", "title": "t", "amount": 1234567, "owner": "ada"});
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(vec![record.clone()])));
    block_on(state.load());
    let table = Orders::table(&state).render().into_string();
    let cell = "class=\"kxed-table-cell kxed-table-number\" style=\"text-align:end\">";
    assert!(table.contains(cell), "{table}");
    assert!(table.contains("¥1,234,567.00"), "{table}");
    let detail = Orders::infolist(&record).render().into_string();
    assert!(!detail.contains("text-align:end"), "{detail}");
    assert!(detail.contains("¥1,234,567.00"), "{detail}");
}
